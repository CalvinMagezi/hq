//! A picture sized for the model.
//!
//! A phone camera photo is 3 to 8 MB. The model reads it at roughly 1.5 megapixels whatever its
//! size, so the rest only costs mobile data: the full file is encoded to base64 (a third larger)
//! and sent with the request, and on a weak link that is the part that times out. [`for_model`]
//! hands the model a copy whose long edge is at most [`MAX_EDGE`] pixels, as a JPEG unless the
//! picture has transparency. A camera also writes where and when a photo was taken into the file;
//! a copy never carries that. The original stays where it is.
//!
//! A provider refuses the whole request over one picture it cannot take, so a file that is not
//! really a picture, or stays too large, is not sent at all: the turn goes on with the words read
//! from it.

use std::path::{Path, PathBuf};

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, imageops::FilterType};
use sha2::{Digest, Sha256};

/// The longest side the model gets, in pixels. Providers scale a large picture down to about this
/// themselves, so nothing a model could read is lost.
pub const MAX_EDGE: u32 = 2000;

/// A picture this small in bytes and within [`MAX_EDGE`] is sent as it is.
const KEEP_AS_IS_BYTES: u64 = 400 * 1024;

/// Pictures above this many pixels are not decoded here: a phone hub holds the decoded picture in
/// memory, 3 bytes a pixel. A 64 megapixel camera is just inside it.
const MAX_PIXELS: u64 = 64 * 1024 * 1024;

/// The largest file and the longest side sent. The strictest service HQ talks to takes 5 MB of
/// base64 a picture (3.7 MB of file), and Claude takes 8,000 pixels a side.
const MAX_SENT_BYTES: u64 = 3 * 1024 * 1024;
const MAX_SENT_EDGE: u32 = 8000;

/// How long a made copy stays before the next call tidies it away.
const COPY_KEEP_SECS: u64 = 7 * 24 * 60 * 60;

const JPEG_QUALITY: u8 = 82;

/// The path and mime type the model should be given for the picture at `path`, or why it cannot be
/// shown to one.
pub async fn for_model(path: &Path) -> Result<(PathBuf, &'static str), String> {
    let work = path.to_path_buf();
    let sized =
        tokio::task::spawn_blocking(move || hq_panics::guarded(|| prepare(&work, &copy_dir())))
            .await
            .map_err(|e| format!("picture sizing did not finish: {e}"))?;
    if let Err(reason) = &sized {
        tracing::debug!(file = %path.display(), %reason, "picture not sent");
    }
    sized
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

/// The mime type of a format every provider takes. Read from the file's content: a picture saved
/// from the web is often a WebP named `.jpg`, and Claude refuses one whose type is wrong.
fn sendable(format: Option<ImageFormat>) -> Option<&'static str> {
    match format? {
        ImageFormat::Png => Some("image/png"),
        ImageFormat::Jpeg => Some("image/jpeg"),
        ImageFormat::Gif => Some("image/gif"),
        ImageFormat::WebP => Some("image/webp"),
        _ => None,
    }
}

fn jpeg(img: &DynamicImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
        .encode_image(&img.to_rgb8())
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// The file to send for `src`: itself when it is fine as it is, else a copy in `out_dir`.
fn prepare(src: &Path, out_dir: &Path) -> Result<(PathBuf, &'static str), String> {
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
    let reader = open()?;
    let as_it_is = sendable(reader.format()).filter(|_| bytes.len() <= MAX_SENT_BYTES);
    let (w, h) = reader.into_dimensions().map_err(|e| e.to_string())?;
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(format!("{w}x{h} is too large to show"));
    }

    let mut decoder = open()?.into_decoder().map_err(|e| e.to_string())?;
    // The camera's own notes (place, time, which way up) are in EXIF, and photo apps write them as
    // XMP or IPTC too. A file with any is copied.
    let noted = !matches!(
        (
            decoder.exif_metadata(),
            decoder.xmp_metadata(),
            decoder.iptc_metadata()
        ),
        (Ok(None), Ok(None), Ok(None))
    );
    let as_it_is = as_it_is.filter(|_| !noted && w.max(h) <= MAX_SENT_EDGE);
    if let Some(mime) = as_it_is
        && w.max(h) <= MAX_EDGE
        && bytes.len() <= KEEP_AS_IS_BYTES
    {
        return Ok((src.to_path_buf(), mime));
    }
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    if img.width().max(img.height()) > MAX_EDGE {
        img = img.resize(MAX_EDGE, MAX_EDGE, FilterType::Triangle);
    }

    let (mut ext, mut mime, mut out) = ("jpg", "image/jpeg", Vec::new());
    if img.color().has_alpha() {
        (ext, mime) = ("png", "image/png");
        img.write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png)
            .map_err(|e| e.to_string())?;
    }
    if out.is_empty() || out.len() as u64 > MAX_SENT_BYTES {
        (ext, mime, out) = ("jpg", "image/jpeg", jpeg(&img)?);
    }
    // A copy that is not smaller is no use, unless the original cannot go.
    if let Some(mime) = as_it_is
        && out.len() as u64 >= bytes.len()
    {
        return Ok((src.to_path_buf(), mime));
    }
    if out.len() as u64 > MAX_SENT_BYTES {
        return Err("too large to show".to_string());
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
    Ok((copy, mime))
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

        let (copy, mime) = prepare(&src, &dir.path().join("out")).unwrap();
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
        assert_eq!(
            prepare(&src, &dir.path().join("out")).unwrap(),
            (src, "image/png")
        );
    }

    #[test]
    fn a_picture_with_transparency_stays_a_png_unless_that_is_too_heavy() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("alpha.png");
        let rgba = image::RgbaImage::from_fn(2200, 1400, |x, y| {
            let v = (x / 100 * 20 + y / 100) as u8;
            image::Rgba([v, v, 7, if x < 1100 { 255 } else { 128 }])
        });
        rgba.save(&src).unwrap();
        let (copy, mime) = prepare(&src, &dir.path().join("out")).unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(image::image_dimensions(&copy).unwrap().0, MAX_EDGE);

        let heavy = dir.path().join("heavy.png");
        let noise = noisy(1500, 1400);
        image::RgbaImage::from_fn(1500, 1400, |x, y| {
            let p = noise.get_pixel(x, y);
            image::Rgba([p[0], p[1], p[2].wrapping_add(p[0] / 3), p[0] | 1])
        })
        .save(&heavy)
        .unwrap();
        assert!(std::fs::metadata(&heavy).unwrap().len() > MAX_SENT_BYTES);
        let (copy, mime) = prepare(&heavy, &dir.path().join("out")).unwrap();
        assert_eq!(mime, "image/jpeg");
        assert!(std::fs::metadata(&copy).unwrap().len() <= MAX_SENT_BYTES);
    }

    #[test]
    fn a_file_that_is_not_a_picture_is_not_sent() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("note.png");
        std::fs::write(&src, b"not a picture").unwrap();
        assert!(prepare(&src, &dir.path().join("out")).is_err());
    }

    /// `jpeg` with an APP1 block of a one-entry TIFF directory: Orientation (0x0112) = 6, "rotate
    /// 90 clockwise".
    fn stored_sideways(mut jpeg: Vec<u8>) -> Vec<u8> {
        let mut exif =
            b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
        let mut app1 = vec![0xFF, 0xE1];
        app1.extend(((exif.len() + 2) as u16).to_be_bytes());
        app1.append(&mut exif);
        jpeg.splice(2..2, app1);
        jpeg
    }

    /// A phone stores a portrait photo sideways and says so in EXIF, beside the place and the time.
    /// The copy has no EXIF, so it must be turned the right way up before it is saved. A small
    /// photo is copied too, or its notes would go with it.
    #[test]
    fn a_photo_with_camera_notes_comes_out_upright_and_without_them() {
        let dir = tempfile::tempdir().unwrap();
        for (w, h) in [(2400, 1600), (240, 160)] {
            let plain = dir.path().join("plain.jpg");
            write_jpeg(&plain, &noisy(w, h), 60);
            let src = dir.path().join(format!("sideways-{w}.jpg"));
            std::fs::write(&src, stored_sideways(std::fs::read(&plain).unwrap())).unwrap();

            let (copy, _) = prepare(&src, &dir.path().join("out")).unwrap();
            assert_ne!(copy, src);
            let (w, h) = image::image_dimensions(&copy).unwrap();
            assert!(h > w, "{w}x{h} should be portrait after the turn");
            let sent = std::fs::read(&copy).unwrap();
            assert!(!sent.windows(4).any(|b| b == b"Exif"));
        }
    }

    /// A photo app may leave the place in XMP alone.
    #[test]
    fn a_small_photo_with_only_an_apps_notes_is_copied_without_them() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("edited.jpg");
        write_jpeg(&src, &noisy(240, 160), 60);
        let mut jpeg = std::fs::read(&src).unwrap();
        let xmp = b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta exif:GPSLatitude=\"0,18N\"/>";
        let mut app1 = vec![0xFF, 0xE1];
        app1.extend(((xmp.len() + 2) as u16).to_be_bytes());
        app1.extend(xmp);
        jpeg.splice(2..2, app1);
        std::fs::write(&src, jpeg).unwrap();

        let (copy, _) = prepare(&src, &dir.path().join("out")).unwrap();
        assert_ne!(copy, src);
        let sent = std::fs::read(&copy).unwrap();
        assert!(!sent.windows(11).any(|b| b == b"GPSLatitude"));
    }

    #[test]
    fn the_type_comes_from_the_content_not_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("saved-from-the-web.jpg");
        image::RgbImage::from_pixel(30, 20, image::Rgb([9, 9, 9]))
            .save_with_format(&src, ImageFormat::WebP)
            .unwrap();
        let (path, mime) = prepare(&src, &dir.path().join("out")).unwrap();
        assert_eq!((path, mime), (src, "image/webp"));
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
    async fn a_broken_file_says_why_it_is_not_sent() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("broken.jpg");
        std::fs::write(&src, b"nope").unwrap();
        assert!(for_model(&src).await.is_err());
    }
}
