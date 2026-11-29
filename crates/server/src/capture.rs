use crate::http::{Error, Feedback, INVALID};
use axum::extract::{FromRequest, Multipart, Request};

pub async fn parse(req: Request) -> Result<(Feedback, String, Option<Vec<u8>>), Error> {
    let mut form = Multipart::from_request(req, &())
        .await
        .map_err(|_| INVALID)?;
    let (mut comment, mut path, mut png) = (None, None, None);
    while let Some(field) = form
        .next_field()
        .await
        .map_err(|e| Error(e.status(), "invalid_request"))?
    {
        match field.name() {
            Some("comment") if comment.is_none() => {
                comment = Some(field.text().await.map_err(|_| INVALID)?)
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
            Some("screenshot") if png.is_none() => {
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|e| Error(e.status(), "invalid_request"))?;
                if bytes.len() > 4 * 1024 * 1024 {
                    return Err(INVALID);
                }
                png = Some(
                    tokio::task::spawn_blocking(move || validate(&bytes))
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
