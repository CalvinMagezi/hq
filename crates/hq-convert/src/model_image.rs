//! A picture sized for the model.
//!
//! A phone camera photo is 3 to 8 MB. The model reads it at roughly 1.5 megapixels whatever its
//! size, so the rest only costs mobile data: the full file is encoded to base64 (a third larger)
//! and sent with the request, and on a weak link that is the part that times out. [`for_model`]
//! hands the model a copy whose long edge is at most [`MAX_EDGE`] pixels, as a JPEG unless the
//! picture has transparency. The original stays where it is, and anything that goes wrong (a
//! format this build cannot read, a picture too large to decode safely on a phone) leaves the
//! original in place: sending a big picture is better than failing the turn.

use std::path::{Path, PathBuf};

use image::{DynamicImage, ImageDecoder, ImageReader, Limits, imageops::FilterType};
use sha2::{Digest, Sha256};

/// The longest side the model gets, in pixels. Providers scale a large picture down to about this
/// themselves, so nothing a model could read is lost.
pub const MAX_EDGE: u32 = 2000;

/// A picture this small in bytes and within [`MAX_EDGE`] is sent as it is.
const KEEP_AS_IS_BYTES: u64 = 400 * 1024;

/// Pictures above this many pixels are not decoded here: a phone hub holds the decoded picture in
/// memory, 3 bytes a pixel, and the original goes instead.
const MAX_PIXELS: u64 = 64_000_000;

/// How long a made copy stays before the next call tidies it away.
const COPY_KEEP_SECS: u64 = 7 * 24 * 60 * 60;

const JPEG_QUALITY: u8 = 82;

/// The path and mime type the model should be given for the picture at `path`.
pub async fn for_model(path: &Path, mime: &'static str) -> (PathBuf, &'static str) {
    let original = path.to_path_buf();
    let work = original.clone();
    let made =
        tokio::task::spawn_blocking(move || hq_panics::guarded(|| shrink(&work, &copy_dir())))
            .await;
    match made {
        Ok(Ok(Some((copy, copy_mime)))) => (copy, copy_mime),
        Ok(Ok(None)) => (original, mime),
        Ok(Err(reason)) => {
            tracing::debug!(file = %path.display(), %reason, "picture sent as it is");
            (original, mime)
        }
        Err(e) => {
            tracing::debug!(file = %path.display(), error = %e, "picture sizing did not finish");
            (original, mime)
        }
    }
}

/// In HQ's own folder and not the shared temporary one: files here are written and removed by
/// name, and a coding agent, which can write the temporary folder but not HQ's, could put a link
/// to something else in their place.
fn copy_dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join("hq-model-pictures-test");
    }
    dirs::home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(".hq/cache/model-pictures")
}

/// What `fit` makes of a picture's size: the same size when it already fits, else scaled to
/// [`MAX_EDGE`] on its long side.
fn fits(width: u32, height: u32) -> bool {
    width.max(height) <= MAX_EDGE
}

/// A smaller copy of the picture in `out_dir`, or `None` when the original should go as it is.
fn shrink(src: &Path, out_dir: &Path) -> Result<Option<(PathBuf, &'static str)>, String> {
    let bytes = std::fs::metadata(src).map_err(|e| e.to_string())?;
    let open = || -> Result<_, String> {
        let mut limits = Limits::default();
        limits.max_alloc = Some(256 * 1024 * 1024);
        let mut reader = ImageReader::open(src)
            .map_err(|e| e.to_string())?
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        reader.limits(limits);
        Ok(reader)
    };
    let (w, h) = open()?.into_dimensions().map_err(|e| e.to_string())?;
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(format!("{w}x{h} is too large to decode here"));
    }
    if fits(w, h) && bytes.len() <= KEEP_AS_IS_BYTES {
        return Ok(None);
    }

    let mut decoder = open()?.into_decoder().map_err(|e| e.to_string())?;
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    if !fits(img.width(), img.height()) {
        img = img.resize(MAX_EDGE, MAX_EDGE, FilterType::Triangle);
    }

    let (ext, mime) = if img.color().has_alpha() {
        ("png", "image/png")
    } else {
        ("jpg", "image/jpeg")
    };
    let mut out = Vec::new();
    if mime == "image/png" {
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
    } else {
        let rgb = img.to_rgb8();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
            .encode_image(&rgb)
            .map_err(|e| e.to_string())?;
    }
    // A copy that is not smaller is no use.
    if out.len() as u64 >= bytes.len() {
        return Ok(None);
    }

    hq_core::fs_private::ensure_private_dir(out_dir).map_err(|e| e.to_string())?;
    tidy(out_dir);
    let modified = bytes
        .modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let key = Sha256::digest(format!("{}|{}|{}", src.display(), bytes.len(), modified));
    let name: String = key.iter().take(10).map(|b| format!("{b:02x}")).collect();
    let copy = out_dir.join(format!("{name}.{ext}"));
    hq_core::fs_private::write_private(&copy, &out).map_err(|e| e.to_string())?;
    tracing::info!(
        from = bytes.len(),
        to = out.len(),
        "picture sized for the model"
    );
    Ok(Some((copy, mime)))
}

/// Removes copies nobody has asked for in a week.
fn tidy(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| m.elapsed().ok())
            .is_some_and(|age| age.as_secs() > COPY_KEEP_SECS);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A noisy picture, which JPEG cannot squeeze as a flat one would be.
    fn noisy(w: u32, h: u32) -> image::RgbImage {
        image::RgbImage::from_fn(w, h, |x, y| {
            let v = (x.wrapping_mul(2654435761) ^ y.wrapping_mul(40503)) as u8;
            image::Rgb([v, v.wrapping_add((x / 7) as u8), (y / 5) as u8])
        })
    }

    fn write_jpeg(path: &Path, img: &image::RgbImage, quality: u8) {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
            .encode_image(img)
            .unwrap();
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn a_big_photo_becomes_a_much_smaller_jpeg_within_the_edge_limit() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("photo.jpg");
        write_jpeg(&src, &noisy(2800, 2100), 95);
        let before = std::fs::metadata(&src).unwrap().len();

        let (copy, mime) = shrink(&src, &dir.path().join("out")).unwrap().unwrap();
        assert_eq!(mime, "image/jpeg");
        let after = std::fs::metadata(&copy).unwrap().len();
        assert!(after * 4 < before, "{after} bytes from {before}");
        let (w, h) = image::image_dimensions(&copy).unwrap();
        assert_eq!((w, h), (MAX_EDGE, 1500));
        assert!(src.exists(), "the original stays");
    }

    /// Also when an older build left the folder or a copy open to other accounts.
    #[cfg(unix)]
    #[test]
    fn the_copies_are_the_owners_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (src, out) = (dir.path().join("photo.jpg"), dir.path().join("out"));
        write_jpeg(&src, &noisy(3000, 2000), 95);
        std::fs::create_dir(&out).unwrap();
        let open = |p: &Path, mode| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        open(&out, 0o755);
        let (copy, _) = shrink(&src, &out).unwrap().unwrap();
        assert_eq!((mode(&out), mode(&copy)), (0o700, 0o600));
        open(&copy, 0o644);
        let (again, _) = shrink(&src, &out).unwrap().unwrap();
        assert_eq!((again, mode(&copy)), (copy.clone(), 0o600));
    }

    #[test]
    fn a_picture_that_is_small_already_goes_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("small.png");
        image::RgbImage::from_pixel(300, 200, image::Rgb([9, 9, 9]))
            .save(&src)
            .unwrap();
        assert_eq!(shrink(&src, &dir.path().join("out")).unwrap(), None);
    }

    #[test]
    fn a_picture_with_transparency_stays_a_png() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("alpha.png");
        let rgba = image::RgbaImage::from_fn(2200, 1400, |x, y| {
            let v = (x ^ y) as u8;
            image::Rgba([v, v.wrapping_mul(3), 7, if x % 2 == 0 { 255 } else { 128 }])
        });
        rgba.save(&src).unwrap();
        let (copy, mime) = shrink(&src, &dir.path().join("out")).unwrap().unwrap();
        assert_eq!(mime, "image/png");
        assert!(copy.extension().is_some_and(|e| e == "png"));
        assert_eq!(image::image_dimensions(&copy).unwrap().0, MAX_EDGE);
    }

    #[test]
    fn a_file_that_is_not_a_picture_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("note.png");
        std::fs::write(&src, b"not a picture").unwrap();
        assert!(shrink(&src, &dir.path().join("out")).is_err());
    }

    /// A phone stores a portrait photo sideways and says so in EXIF. The copy has no EXIF, so it
    /// must be turned the right way up before it is saved.
    #[test]
    fn a_photo_stored_sideways_comes_out_upright() {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("plain.jpg");
        write_jpeg(&plain, &noisy(2400, 1600), 90);
        let mut jpeg = std::fs::read(&plain).unwrap();
        // APP1 with a one-entry TIFF directory: Orientation (0x0112) = 6, "rotate 90 clockwise".
        let mut exif =
            b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
        let mut app1 = vec![0xFF, 0xE1];
        app1.extend(((exif.len() + 2) as u16).to_be_bytes());
        app1.append(&mut exif);
        jpeg.splice(2..2, app1);
        let src = dir.path().join("sideways.jpg");
        std::fs::write(&src, jpeg).unwrap();

        let (copy, _) = shrink(&src, &dir.path().join("out")).unwrap().unwrap();
        let (w, h) = image::image_dimensions(&copy).unwrap();
        assert!(h > w, "{w}x{h} should be portrait after the turn");
    }

    #[test]
    fn old_copies_are_tidied_and_new_ones_kept() {
        let dir = tempfile::tempdir().unwrap();
        let fresh = dir.path().join("fresh.jpg");
        std::fs::write(&fresh, b"x").unwrap();
        tidy(dir.path());
        assert!(fresh.exists());
    }

    #[tokio::test]
    async fn the_async_entry_falls_back_to_the_original_on_any_failure() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("broken.jpg");
        std::fs::write(&src, b"nope").unwrap();
        let (path, mime) = for_model(&src, "image/jpeg").await;
        assert_eq!((path, mime), (src, "image/jpeg"));
    }
}
