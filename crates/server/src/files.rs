use crate::{
    database::Connection,
    http::{Error, INVALID, LIMITED},
};
use axum::{extract::multipart::Field, http::StatusCode, response::IntoResponse};
use std::io::{Cursor, Read};
use uuid::Uuid;

const MIB: usize = 1024 * 1024;
pub const REQUEST_LIMIT: usize = 25 * MIB;
const TOO_LARGE: Error = Error(StatusCode::PAYLOAD_TOO_LARGE, "attachment_limit");
pub struct File {
    name: String,
    mime: &'static str,
    bytes: Vec<u8>,
    hash: Vec<u8>,
}

pub async fn observe_upload(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if !req
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("multipart/form-data"))
    {
        return next.run(req).await;
    }
    // Bound the entire request lifetime, including buffered files waiting for a DB write.
    static UPLOADS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    handle_upload(&UPLOADS, std::time::Duration::from_secs(120), next.run(req)).await
}

async fn handle_upload(
    slots: &tokio::sync::Semaphore,
    deadline: std::time::Duration,
    handler: impl Future<Output = axum::response::Response>,
) -> axum::response::Response {
    let Ok(_permit) = slots.try_acquire() else {
        return LIMITED.into_response();
    };
    let started = std::time::Instant::now();
    let response = tokio::time::timeout(deadline, handler)
        .await
        .unwrap_or_else(|_| Error(StatusCode::REQUEST_TIMEOUT, "upload_timed_out").into_response());
    tracing::info!(
        status = response.status().as_u16(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        "multipart upload finished"
    );
    response
}

pub async fn collect(files: &mut Vec<File>, field: Field<'_>) -> Result<(), Error> {
    let start = std::time::Instant::now();
    let result = read_file(files, field).await;
    match &result {
        Ok(()) => tracing::info!(
            elapsed_ms = start.elapsed().as_millis() as u64,
            "attachment field processed"
        ),
        Err(error) => tracing::info!(
            reason = error.1,
            status = error.0.as_u16(),
            "attachment rejected"
        ),
    }
    result
}

async fn read_file(files: &mut Vec<File>, mut field: Field<'_>) -> Result<(), Error> {
    let name = field
        .file_name()
        .unwrap_or("")
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_owned();
    let mut bytes = Vec::new();
    let remaining = 20 * MIB - files.iter().map(|f| f.bytes.len()).sum::<usize>();
    while let Some(chunk) = field
        .chunk()
        .await
        .map_err(|e| Error(e.status(), "invalid_request"))?
    {
        if files.len() >= 5 || bytes.len() + chunk.len() > remaining.min(10 * MIB) {
            return Err(TOO_LARGE);
        }
        bytes.extend_from_slice(&chunk);
    }
    if name.is_empty() && bytes.is_empty() {
        return Ok(());
    }
    if name.is_empty() || name.len() > 255 || name.chars().any(char::is_control) || bytes.is_empty()
    {
        return Err(INVALID);
    }
    static VALIDATORS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let permit = tokio::time::timeout(std::time::Duration::from_secs(2), VALIDATORS.acquire())
        .await
        .map_err(|_| LIMITED)?
        .map_err(crate::http::internal)?;
    let file = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mime = validate(&name, &bytes)?;
        let hash = ring::digest::digest(&ring::digest::SHA256, &bytes)
            .as_ref()
            .to_vec();
        Ok::<_, Error>(File {
            name,
            mime,
            bytes,
            hash,
        })
    })
    .await
    .map_err(crate::http::internal)??;
    files.push(file);
    Ok(())
}

fn validate(name: &str, bytes: &[u8]) -> Result<&'static str, Error> {
    use image::ImageFormat;
    let extension = name.rsplit_once('.').ok_or(INVALID)?.1.to_ascii_lowercase();
    match extension.as_str() {
        "png" | "jpeg" | "jpg" | "webp" => {
            let format = match extension.as_str() {
                "png" => ImageFormat::Png,
                "webp" => ImageFormat::WebP,
                _ => ImageFormat::Jpeg,
            };
            if image::guess_format(bytes).ok() != Some(format) {
                return Err(INVALID);
            }
            let reader = || image::ImageReader::with_format(Cursor::new(bytes), format);
            let (w, h) = reader().into_dimensions().map_err(|_| INVALID)?;
            if u64::from(w) * u64::from(h) > 16_000_000 {
                return Err(INVALID);
            }
            reader().decode().map_err(|_| INVALID)?;
            Ok(format.to_mime_type())
        }
        "txt" | "csv" => {
            let content = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
            if content
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            {
                return Err(INVALID);
            }
            Ok(if extension == "txt" {
                "text/plain"
            } else {
                "text/csv"
            })
        }
        "pdf" if pdf_structure(bytes) => Ok("application/pdf"),
        "docx" | "xlsx" => office(&extension, bytes),
        _ => Err(INVALID),
    }
}

// Check the signature and the final cross-reference pointer without interpreting
// streams or executing any document content. PDFs are always downloads.
fn pdf_structure(bytes: &[u8]) -> bool {
    if !matches!(
        bytes.get(..8),
        Some([b'%', b'P', b'D', b'F', b'-', b'1' | b'2', b'.', b'0'..=b'9'])
    ) {
        return false;
    }
    let Some(end) = bytes.trim_ascii_end().strip_suffix(b"%%EOF") else {
        return false;
    };
    let tail = &end[end.len().saturating_sub(1024)..];
    let Some(index) = tail.windows(9).rposition(|v| v == b"startxref") else {
        return false;
    };
    let Ok(value) = std::str::from_utf8(tail[index + 9..].trim_ascii()) else {
        return false;
    };
    let Ok(offset) = value.parse::<usize>() else {
        return false;
    };
    // Cross-reference streams start with an indirect object number.
    bytes
        .get(offset..)
        .is_some_and(|s| s.starts_with(b"xref") || s.first().is_some_and(u8::is_ascii_digit))
}

fn office(ext: &str, bytes: &[u8]) -> Result<&'static str, Error> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| INVALID)?;
    if zip.len() > 4096
        || zip.file_names().any(|n| {
            let lower = n.to_ascii_lowercase();
            lower.contains("vbaproject") || lower.contains("macrosheets/")
        })
    {
        return Err(INVALID);
    }
    let (main, subtype, mime) = if ext == "docx" {
        (
            "word/document.xml",
            "wordprocessingml.document",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        )
    } else {
        (
            "xl/workbook.xml",
            "spreadsheetml.sheet",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        )
    };
    zip.by_name(main).map_err(|_| INVALID)?;
    let relationships: Vec<String> = zip
        .file_names()
        .filter(|n| n.to_ascii_lowercase().ends_with(".rels"))
        .map(str::to_owned)
        .collect();
    let mut budget = 2 * 1024 * 1024;
    for name in relationships {
        let mut xml = String::new();
        zip.by_name(&name)
            .map_err(|_| INVALID)?
            .take(budget as u64 + 1)
            .read_to_string(&mut xml)
            .map_err(|_| INVALID)?;
        if xml.len() > budget {
            return Err(INVALID);
        }
        budget -= xml.len();
        let doc = roxmltree::Document::parse(&xml).map_err(|_| INVALID)?;
        if doc
            .descendants()
            .filter_map(|node| node.attribute("Type"))
            .any(|value| {
                let value = value.to_ascii_lowercase();
                value.contains("vbaproject") || value.contains("macrosheet")
            })
        {
            return Err(INVALID);
        }
    }
    let mut manifest = String::new();
    zip.by_name("[Content_Types].xml")
        .map_err(|_| INVALID)?
        .take(1024 * 1024 + 1)
        .read_to_string(&mut manifest)
        .map_err(|_| INVALID)?;
    if manifest.len() > 1024 * 1024 {
        return Err(INVALID);
    }
    let doc = roxmltree::Document::parse(&manifest).map_err(|_| INVALID)?;
    const TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
    if !doc.root_element().has_tag_name((TYPES_NS, "Types")) {
        return Err(INVALID);
    }
    let mut found = false;
    for node in doc.descendants().filter(|n| n.is_element()) {
        let kind = node
            .attribute("ContentType")
            .unwrap_or("")
            .to_ascii_lowercase();
        if kind.contains("macro") || kind.contains("vba") {
            return Err(INVALID);
        }
        found |= node.has_tag_name((TYPES_NS, "Override"))
            && node.attribute("PartName").and_then(|n| n.strip_prefix('/')) == Some(main)
            && kind == format!("application/vnd.openxmlformats-officedocument.{subtype}.main+xml");
    }
    found.then_some(mime).ok_or(INVALID)
}

pub async fn matches(
    db: &mut Connection,
    r: &str,
    m: Option<i64>,
    files: &[File],
) -> sqlx::Result<bool> {
    let saved: Vec<(String, Vec<u8>)> = sqlx::query_as(
        "SELECT name,digest FROM feedback_files WHERE report=$1 AND message IS NOT DISTINCT FROM $2 ORDER BY position"
    )
    .bind(r)
    .bind(m)
    .fetch_all(db)
    .await?;
    Ok(saved.len() == files.len()
        && saved
            .iter()
            .zip(files)
            .all(|((n, h), f)| n == &f.name && h == &f.hash))
}
pub async fn fits(db: &mut Connection, p: Uuid, png: usize, files: &[File]) -> sqlx::Result<bool> {
    let added = png + files.iter().map(|f| f.bytes.len()).sum::<usize>();
    if added == 0 {
        return Ok(true);
    }
    let stored: i64 = sqlx::query_scalar(
        "SELECT CAST(
            (SELECT coalesce(sum(length(png)),0) FROM attachments
             JOIN reports ON reports.id=attachments.report WHERE project=$1) +
            (SELECT coalesce(sum(size),0) FROM feedback_files
             JOIN reports ON reports.id=feedback_files.report WHERE project=$1)
         AS BIGINT)",
    )
    .bind(p)
    .fetch_one(db)
    .await?;
    let fits = stored + added as i64 <= 1024 * MIB as i64;
    tracing::info!(
        stored_bytes = stored,
        requested_bytes = added,
        within_quota = fits,
        "project file quota checked"
    );
    Ok(fits)
}
pub async fn save(
    db: &mut Connection,
    r: &str,
    m: Option<i64>,
    files: &[File],
) -> sqlx::Result<()> {
    for (i, f) in files.iter().enumerate() {
        sqlx::query(
            "INSERT INTO feedback_files(id,report,message,position,name,mime,size,digest,content)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(r)
        .bind(m)
        .bind(i as i64)
        .bind(&f.name)
        .bind(f.mime)
        .bind(f.bytes.len() as i64)
        .bind(&f.hash)
        .bind(&f.bytes)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn package(main: &str, subtype: &str, macro_part: bool) -> Vec<u8> {
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        archive.start_file("[Content_Types].xml", options).unwrap();
        write!(archive,"<Types xmlns='http://schemas.openxmlformats.org/package/2006/content-types'><Override PartName='/{main}' ContentType='application/vnd.openxmlformats-officedocument.{subtype}.main+xml'/></Types>").unwrap();
        archive.start_file(main, options).unwrap();
        archive.write_all(b"<root/>").unwrap();
        if macro_part {
            archive.start_file("xl/vbaProject.bin", options).unwrap();
        }
        archive.finish().unwrap().into_inner()
    }

    #[test]
    fn supported_formats_and_mislabeled_files() {
        use image::{DynamicImage, ImageFormat};
        for (name, format) in [
            ("a.png", ImageFormat::Png),
            ("a.jpg", ImageFormat::Jpeg),
            ("a.webp", ImageFormat::WebP),
        ] {
            let mut out = Cursor::new(Vec::new());
            DynamicImage::new_rgb8(2, 2)
                .write_to(&mut out, format)
                .unwrap();
            assert!(validate(name, out.get_ref()).is_ok());
            assert!(validate(name, b"unexpected").is_err());
        }
        for (name, main, subtype) in [
            ("a.xlsx", "xl/workbook.xml", "spreadsheetml.sheet"),
            ("a.docx", "word/document.xml", "wordprocessingml.document"),
        ] {
            assert!(validate(name, &package(main, subtype, false)).is_ok());
            assert!(validate(name, &package(main, subtype, true)).is_err());
        }
        for (name, content) in [
            ("a.txt", "notes"),
            ("a.csv", "a,b\n1,2"),
            ("a.pdf", "%PDF-1.7\nxref\n0 0\nstartxref\n9\n%%EOF"),
        ] {
            assert!(validate(name, content.as_bytes()).is_ok());
        }
        for name in ["a.xls", "a.xlsm", "a.doc", "a.docm", "a.mp4", "a.exe"] {
            assert!(validate(name, b"sample").is_err());
        }
        assert!(validate("a.txt", b"a\0b").is_err());
    }
}

#[cfg(test)]
mod limit_tests {
    use super::*;
    use axum::{
        body::Body,
        extract::{DefaultBodyLimit, FromRequest, Multipart, Request},
    };

    async fn parse_sizes(sizes: &[usize]) -> Result<(), Error> {
        let mut bytes = Vec::new();
        for size in sizes {
            bytes.extend_from_slice(b"--f\r\nContent-Disposition: form-data; name=\"attachments\"; filename=\"file.txt\"\r\n\r\n");
            bytes.resize(bytes.len() + size, b'x');
            bytes.extend_from_slice(b"\r\n");
        }
        bytes.extend_from_slice(b"--f--\r\n");
        let req = Request::post("/")
            .header("content-type", "multipart/form-data; boundary=f")
            .body(Body::from(bytes))
            .unwrap();
        // Exercise the real extractor with the route's streaming body limit.
        use axum::{Router, response::IntoResponse, routing::post};
        use tower::ServiceExt;
        let app = Router::new().route(
            "/",
            post(|req: Request| async move {
                let mut form = Multipart::from_request(req, &())
                    .await
                    .map_err(|_| INVALID)?;
                let mut files = Vec::new();
                while let Some(field) = form.next_field().await.map_err(|_| INVALID)? {
                    collect(&mut files, field).await?;
                }
                Ok::<_, Error>(StatusCode::NO_CONTENT.into_response())
            })
            .layer(DefaultBodyLimit::max(REQUEST_LIMIT)),
        );
        let response = app.oneshot(req).await.unwrap();
        if response.status().is_success() {
            Ok(())
        } else {
            Err(Error(response.status(), "limit"))
        }
    }

    #[tokio::test]
    async fn admission_rejects_before_polling_and_releases_on_timeout() {
        let slots = tokio::sync::Semaphore::new(1);
        let occupied = slots.acquire().await.unwrap();
        let rejected = handle_upload(&slots, std::time::Duration::from_secs(1), async {
            panic!("a saturated upload must not poll its handler")
        })
        .await;
        assert_eq!(rejected.status(), StatusCode::TOO_MANY_REQUESTS);
        drop(occupied);
        let expired =
            handle_upload(&slots, std::time::Duration::ZERO, std::future::pending()).await;
        assert_eq!(expired.status(), StatusCode::REQUEST_TIMEOUT);
        let accepted = handle_upload(&slots, std::time::Duration::from_secs(1), async {
            assert_eq!(slots.available_permits(), 0);
            StatusCode::CREATED.into_response()
        })
        .await;
        assert_eq!(accepted.status(), StatusCode::CREATED);
        assert_eq!(slots.available_permits(), 1);
    }

    #[tokio::test]
    async fn limits_apply_to_each_file_count_and_combined_bytes() {
        for sizes in [
            &[MIB * 10 + 1][..],
            &[1, 1, 1, 1, 1, 1],
            &[MIB * 10, MIB * 10, 1],
        ] {
            let error = parse_sizes(sizes).await.err().unwrap();
            assert_eq!(error.0, StatusCode::PAYLOAD_TOO_LARGE);
        }
        assert!(parse_sizes(&[MIB * 10, MIB * 10]).await.is_ok());
    }
}

#[cfg(all(test, feature = "postgres"))]
mod postgres {
    use super::*;
    use crate::{config::ProjectConfig, secrets::Secrets, store::Store};
    use hintstitch_core::{Submission, SubmitResult, Visitor};
    use std::{collections::BTreeMap, path::Path};

    #[tokio::test]
    async fn concurrent_postgres_file_retries_commit_one_copy() {
        let project = Uuid::new_v4();
        let store = Store::connect(
            Path::new(""),
            BTreeMap::from([(
                project,
                ProjectConfig {
                    name: "Attachments".into(),
                    origin: "https://files.test".into(),
                },
            )]),
            Secrets::new(&[5; 32]).unwrap(),
        )
        .await
        .unwrap();
        let visitor = Visitor {
            project,
            email: "visitor@files.test".into(),
        };
        let content = b"one,two";
        let files = [File {
            name: "sample.csv".into(),
            mime: "text/csv",
            bytes: content.to_vec(),
            hash: ring::digest::digest(&ring::digest::SHA256, content)
                .as_ref()
                .to_vec(),
        }];
        let submit = || {
            store.submit_files(
                Submission::with_attachment(&visitor, "retry", "", true).unwrap(),
                "/",
                None,
                None,
                None,
                &files,
            )
        };
        let (first, second) = tokio::join!(submit(), submit());
        let first = first.unwrap();
        assert_eq!(second.unwrap(), first);
        let SubmitResult::Accepted(id) = first else {
            panic!("file-only report was rejected")
        };
        let stored: Vec<Vec<u8>> =
            sqlx::query_scalar("SELECT content FROM feedback_files WHERE report=$1")
                .bind(&id)
                .fetch_all(&store.db)
                .await
                .unwrap();
        assert_eq!(stored, vec![content.to_vec()]);
    }
}
