//! A screenshot on its way to the model: a picture it can see, not a wall of base64.
//!
//! The extension hands the image back as text. It is decoded here, scaled down, and written under
//! HQ's own folder, which no helper's sandbox opens; the reply names the file under
//! `hq_tool_api::pictures::KEY`, and the session shows it to the model. Old files are removed on
//! the next screenshot.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{GenericImageView, ImageReader, Limits};
use serde_json::{Value, json};

use super::{MAX_IMAGE_B64, NOTE_FOR_PAGES};

/// Longest side of what the model gets: about 1,200 tokens, and a page's text still reads.
const MAX_EDGE: u32 = 1280;
/// A screenshot shows the owner's signed-in pages, so it does not linger.
const KEEP: Duration = Duration::from_secs(6 * 60 * 60);

fn dir() -> PathBuf {
    hq_core::config::HqConfig::hq_dir().join("browser/shots")
}

fn sweep(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > KEEP));
        if old && entry.file_name().to_string_lossy().starts_with("shot-") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    open.open(path)?.write_all(bytes)?;
    Ok(())
}

/// Writes the scaled picture into `dir` and says what it is.
fn keep(dir: &Path, data_b64: &str) -> Result<(PathBuf, u32, u32)> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data_b64)
        .context("the screenshot was not readable")?;
    let mut reader = ImageReader::new(Cursor::new(&bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut picture = reader
        .decode()
        .context("the screenshot was not a picture")?;
    let (width, height) = picture.dimensions();
    if width.max(height) > MAX_EDGE {
        picture = picture.resize(MAX_EDGE, MAX_EDGE, FilterType::Triangle);
    }
    let (width, height) = picture.dimensions();
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 80).encode_image(&picture.to_rgb8())?;
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("shot-{}.jpg", uuid::Uuid::new_v4()));
    write_private(&path, &jpeg)?;
    Ok((path, width, height))
}

fn reply_in(dir: &Path, r: &Value) -> Result<Value> {
    let data = r["data_b64"].as_str().unwrap_or("");
    if data.is_empty() || data.len() > MAX_IMAGE_B64 {
        bail!("the screenshot was empty or too large; clip a smaller area");
    }
    sweep(dir);
    let (path, width, height) = keep(dir, data)?;
    let mut out = json!({
        "tab_id": r["tab_id"],
        "width": width,
        "height": height,
        "picture": "The screenshot comes with this result, for you to look at.",
        "note": NOTE_FOR_PAGES,
    });
    out[hq_tool_api::pictures::KEY] = json!([path.to_string_lossy()]);
    Ok(out)
}

/// Keeps a picture of a test browser's page the same way: scaled, private, swept, and named under
/// the key that shows it to the model.
pub(crate) fn kept(data_b64: &str) -> Result<PathBuf> {
    if data_b64.is_empty() || data_b64.len() > MAX_IMAGE_B64 {
        bail!("the picture was empty or too large");
    }
    let dir = dir();
    sweep(&dir);
    keep(&dir, data_b64).map(|(path, _, _)| path)
}

pub(super) fn reply(r: &Value) -> Value {
    reply_in(&dir(), r).unwrap_or_else(|why| json!({ "error": why.to_string() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_b64(width: u32, height: u32) -> String {
        let picture = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            width,
            height,
            [9, 9, 9].into(),
        ));
        let mut bytes = Vec::new();
        picture
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    #[test]
    fn a_screenshot_comes_back_as_a_picture_file_and_never_as_text() {
        let dir = tempfile::tempdir().unwrap();
        let data = png_b64(2560, 1440);
        let out = reply_in(dir.path(), &json!({ "tab_id": 4, "data_b64": data })).unwrap();
        assert_eq!(
            (out["width"].as_u64(), out["height"].as_u64()),
            (Some(1280), Some(720))
        );
        assert!(
            !out.to_string().contains(&data[..40]),
            "no base64 in the text"
        );
        let file = out[hq_tool_api::pictures::KEY][0].as_str().unwrap();
        assert!(image::open(file).is_ok());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let mut lifted = out.clone();
        for tool in [super::super::TOOL, "helper_browser"] {
            let got = hq_tool_api::pictures::take(tool, &mut lifted.clone());
            assert_eq!(got.len(), 1, "{tool} may hand over pictures");
        }
        hq_tool_api::pictures::take(super::super::TOOL, &mut lifted);
        assert!(lifted.get(hq_tool_api::pictures::KEY).is_none());
    }

    #[test]
    fn what_is_not_a_picture_is_said_in_words() {
        let dir = tempfile::tempdir().unwrap();
        for data in ["", "QUJD", "!!"] {
            assert!(
                reply_in(dir.path(), &json!({ "data_b64": data })).is_err(),
                "{data:?}"
            );
        }
        let big = "A".repeat(MAX_IMAGE_B64 + 1);
        assert!(reply_in(dir.path(), &json!({ "data_b64": big })).is_err());
    }
}
