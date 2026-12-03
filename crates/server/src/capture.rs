use crate::http::{Error, Feedback, INVALID};
use axum::extract::{FromRequest, Multipart, Request};

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Context {
    pub width: u32,
    pub height: u32,
    pub elements: Vec<Element>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<serde_json::Map<String, serde_json::Value>>,
}
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Element {
    pub tag: String,
    pub note: String,
    pub bounds: [i32; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<[i32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing: Option<Drawing>,
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Drawing {
    pub color: String,
    pub points: Vec<[i32; 2]>,
}

pub async fn parse(
    req: Request,
) -> Result<
    (
        Feedback,
        String,
        Option<Vec<u8>>,
        Option<Context>,
        Option<String>,
        Vec<crate::files::File>,
    ),
    Error,
> {
    let mut form = Multipart::from_request(req, &())
        .await
        .map_err(|_| INVALID)?;
    let (mut comment, mut path, mut png) = (None, None, None);
    let mut context = None;
    let mut build = None;
    let mut files = Vec::new();
    while let Some(field) = form
        .next_field()
        .await
        .map_err(|e| Error(e.status(), "invalid_request"))?
    {
        match field.name() {
            Some("attachments") => crate::files::collect(&mut files, field).await?,
            Some("comment") if comment.is_none() => {
                comment = Some(field.text().await.map_err(|_| INVALID)?)
            }
            Some("buildId") if build.is_none() => {
                let value = field.text().await.map_err(|_| INVALID)?;
                if !crate::build_source::valid_key(&value) {
                    return Err(INVALID);
                }
                build = Some(value);
            }
            Some("path") if path.is_none() => {
                let value = field.text().await.map_err(|_| INVALID)?;
                if value.len() > 2048
                    || !value.starts_with('/')
                    || value.contains(['?', '#'])
                    || value.chars().any(char::is_control)
                {
                    return Err(INVALID);
                }
                path = Some(value);
            }
            Some("context") if context.is_none() => {
                let bytes = field.bytes().await.map_err(|_| INVALID)?;
                if bytes.len() > 512 * 1024 {
                    return Err(INVALID);
                }
                let value: Context = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
                if value.width == 0
                    || value.height == 0
                    || value.elements.len() > 64
                    || value.elements.iter().any(|e| {
                        e.tag.is_empty()
                            || e.tag.len() > 64
                            || e.note.chars().count() > 1024
                            || e.bounds[2] < 0
                            || e.bounds[3] < 0
                            || e.drawing.as_ref().is_some_and(|d| {
                                !(2..=256).contains(&d.points.len())
                                    || d.color.len() != 7
                                    || !d.color.starts_with('#')
                                    || !d.color.bytes().skip(1).all(|b| b.is_ascii_hexdigit())
                            })
                    })
                {
                    return Err(INVALID);
                }
                context = Some(value);
            }
            Some("screenshot") if png.is_none() => {
                static DECODERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|e| Error(e.status(), "invalid_request"))?;
                if bytes.len() > 4 * 1024 * 1024 {
                    return Err(INVALID);
                }
                let permit = DECODERS.try_acquire().map_err(|_| crate::http::LIMITED)?;
                png = Some(
                    tokio::task::spawn_blocking(move || {
                        let _permit = permit;
                        validate(&bytes)
                    })
                    .await
                    .map_err(crate::http::internal)??,
                );
            }
            _ => return Err(INVALID),
        }
    }
    Ok((
        Feedback {
            comment: comment.ok_or(INVALID)?,
        },
        path.unwrap_or_default(),
        png,
        context,
        build,
        files,
    ))
}

// Decode and re-encode only raster pixels. Strip ancillary chunks and appended data.
fn validate(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let mut decoder = png::Decoder::new(bytes);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|_| INVALID)?;
    let info = reader.info();
    if u64::from(info.width) * u64::from(info.height) > 4_000_000
        || info.animation_control.is_some()
    {
        return Err(INVALID);
    }
    let mut pixels = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut pixels).map_err(|_| INVALID)?;
    reader.finish().map_err(|_| INVALID)?;
    let mut output = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut output, frame.width, frame.height);
        encoder.set_color(frame.color_type);
        encoder.set_depth(frame.bit_depth);
        let mut writer = encoder.write_header().map_err(|_| INVALID)?;
        writer
            .write_image_data(&pixels[..frame.buffer_size()])
            .map_err(|_| INVALID)?;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::Context;
    use serde_json::json;

    #[test]
    fn legacy_and_extended_annotation_metadata_round_trip() {
        let legacy = json!({"tag":"button","note":"Check this","bounds":[10,20,30,40]});
        let drawing = json!({
            "tag":"Drawing","note":"","bounds":[12,24,0,0],"pin":[12,24],
            "drawing":{"color":"#4936ca","points":[[12,24],[32,24]]}
        });
        for element in [legacy, drawing] {
            let input = json!({"width":800,"height":600,"elements":[element]});
            let context: Context = serde_json::from_value(input.clone()).unwrap();
            assert_eq!(serde_json::to_value(context).unwrap(), input);
        }
    }
}
