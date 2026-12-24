//! `look_at_image`: show the model a picture file from the vault.
//!
//! The chat model reads words, and a rendered slide or a screenshot is a picture. This tool hands
//! the picture back as a tool-result picture (`hq_tool_api::pictures`), scaled down so a request
//! that carries it stays small, and the session shows it to a model that can see (`hq-llm`'s
//! `tool_images`). The point is a look-and-fix loop: render what you made (`office_export png`),
//! look at it, and repair what is wrong. For the words in a photo, `ocr_extract_text` is cheaper
//! and runs on the device.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, imageops::FilterType};
use serde_json::{Value, json};

use hq_tool_api::registry::HqTool;

pub const TOOL: &str = "look_at_image";

/// Longest side of the picture the model gets. A slide at this size still reads at body-text
/// size, and a picture costs about `width * height / 750` tokens, so this is about 1,200.
const MAX_EDGE: u32 = 1280;
/// A file larger than this is not opened.
const MAX_FILE_BYTES: u64 = 25 * 1024 * 1024;
/// The most memory one opened picture may take.
const MAX_DECODED_BYTES: u64 = 512 * 1024 * 1024;
/// Pictures one call may show.
const MAX_PER_CALL: usize = 4;
/// A PNG above this many bytes is sent as a JPEG instead.
const PNG_LIMIT: usize = 400 * 1024;
/// Scaled copies older than this are removed on the next call.
const KEEP_COPIES_SECS: u64 = 24 * 3600;

pub struct LookAtImageTool {
    vault: PathBuf,
}

impl LookAtImageTool {
    pub fn new(vault: PathBuf) -> Self {
        Self { vault }
    }
}

/// Where the scaled copies go: outside the vault, so a copy is never mistaken for a note or
/// synced like one. In HQ's own folder and not the shared temporary one, where a coding agent could
/// put a link to something else in a copy's place.
pub(crate) fn copies_dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join("hq-look-test");
    }
    hq_core::config::HqConfig::hq_dir().join("cache/look")
}

/// The file `raw` names, which must be an existing file inside the vault and not in a private
/// folder (`_system`, `_threads`, `_data`), once symlinks are followed.
pub(crate) fn resolve(vault: &Path, raw: &str) -> Result<PathBuf> {
    let root = vault.canonicalize().context("the vault is not reachable")?;
    let rel = match Path::new(raw).strip_prefix(&root) {
        Ok(inside) => inside.to_string_lossy().into_owned(),
        Err(_) => raw.to_string(),
    };
    let parsed = hq_vault::rel_path::RelPath::parse(&rel)?;
    if parsed.is_root() {
        bail!("name a file, not the vault itself");
    }
    if parsed.top_in(hq_vault::rel_path::PRIVATE_FOLDERS).is_some() {
        bail!("{} is private to HQ", rel);
    }
    let full = root
        .join(parsed.normalized())
        .canonicalize()
        .with_context(|| format!("no such file: {rel}"))?;
    if !full.starts_with(&root) {
        bail!("{rel} is outside the vault");
    }
    if let Ok(inner) = full.strip_prefix(&root)
        && hq_vault::rel_path::RelPath::parse(&inner.to_string_lossy())?
            .top_in(hq_vault::rel_path::PRIVATE_FOLDERS)
            .is_some()
    {
        bail!("{rel} is private to HQ");
    }
    if !full.is_file() {
        bail!("{rel} is not a file");
    }
    Ok(full)
}

/// A picture ready to show: where the scaled copy is and the sizes.
pub(crate) struct Prepared {
    pub(crate) file: PathBuf,
    shown: (u32, u32),
    original: (u32, u32),
}

fn flatten(img: DynamicImage) -> DynamicImage {
    if !img.color().has_alpha() {
        return img;
    }
    // A transparent corner would show as black to a model. Put the picture on white.
    let rgba = img.to_rgba8();
    let mut out = image::RgbImage::from_pixel(rgba.width(), rgba.height(), image::Rgb([255; 3]));
    for (x, y, px) in rgba.enumerate_pixels() {
        let a = u32::from(px[3]);
        let blend = |c: u8| ((u32::from(c) * a + 255 * (255 - a)) / 255) as u8;
        out.put_pixel(x, y, image::Rgb([blend(px[0]), blend(px[1]), blend(px[2])]));
    }
    DynamicImage::ImageRgb8(out)
}

pub(crate) fn prepare(src: &Path, dir: &Path) -> Result<Prepared> {
    if ImageFormat::from_path(src).is_err() {
        bail!(
            "{} is not a picture file (png, jpg, gif or webp)",
            src.display()
        );
    }
    let size = std::fs::metadata(src)?.len();
    if size > MAX_FILE_BYTES {
        bail!(
            "{} is {} MB; the limit is {} MB",
            src.display(),
            size >> 20,
            MAX_FILE_BYTES >> 20
        );
    }
    let mut reader = ImageReader::open(src)?.with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    reader.limits(limits);
    let mut decoder = reader
        .into_decoder()
        .context("could not read the picture")?;
    if decoder.total_bytes() > MAX_DECODED_BYTES {
        bail!("{} has too many pixels to open here", src.display());
    }
    // A phone stores an upright photo lying on its side, with a note saying which way is up. The
    // copy made here carries no such note, so it is turned before anyone looks.
    let orientation = decoder.orientation().ok();
    let mut decoded = DynamicImage::from_decoder(decoder).context("could not read the picture")?;
    if let Some(o) = orientation {
        decoded.apply_orientation(o);
    }
    let original = (decoded.width(), decoded.height());
    let mut img = flatten(decoded);
    if original.0.max(original.1) > MAX_EDGE {
        img = img.resize(MAX_EDGE, MAX_EDGE, FilterType::Lanczos3);
    }
    let shown = (img.width(), img.height());

    let mut bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)?;
    let mut ext = "png";
    if bytes.len() > PNG_LIMIT {
        bytes.clear();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 85)
            .encode_image(&img.to_rgb8())?;
        ext = "jpg";
    }

    hq_core::fs_private::ensure_private_dir(dir)?;
    use sha2::{Digest, Sha256};
    let name = format!("look-{}.{ext}", &hex::encode(Sha256::digest(&bytes))[..16]);
    let file = dir.join(name);
    if file.exists() {
        hq_core::fs_private::make_private(&file)?;
    } else {
        hq_core::fs_private::write_private(&file, &bytes)?;
    }
    Ok(Prepared {
        file,
        shown,
        original,
    })
}

/// Remove scaled copies nobody has asked for in a day. Best effort.
pub(crate) fn sweep(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for e in entries.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age.as_secs() > KEEP_COPIES_SECS);
        if old && e.file_name().to_string_lossy().starts_with("look-") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[async_trait]
impl HqTool for LookAtImageTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn description(&self) -> &str {
        "Look at a picture in the vault: a slide or page from office_export png, a screenshot, a photo. \
         The picture is shown to you, scaled down, when your model can see pictures. Use it to check \
         a layout you made and fix what is wrong, not to read a photo's words (ocr_extract_text does \
         that on the device). Up to 4 pictures a call."
    }

    fn search_hint(&self) -> Option<&str> {
        Some("look at see view image picture screenshot slide page png check layout")
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Vault path of a png, jpg, gif or webp file, for example a path from office_export's `files`."
                },
                "paths": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Up to 4 paths, to look at several pages in one call."
                }
            }
        })
    }

    fn category(&self) -> &str {
        "convert"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let mut raw: Vec<String> = Vec::new();
        if let Some(p) = args.get("path").and_then(Value::as_str) {
            raw.push(p.to_string());
        }
        if let Some(list) = args.get("paths").and_then(Value::as_array) {
            raw.extend(list.iter().filter_map(Value::as_str).map(str::to_string));
        }
        raw.dedup();
        if raw.is_empty() {
            bail!("missing required arg: path");
        }
        let skipped = raw.len().saturating_sub(MAX_PER_CALL);
        raw.truncate(MAX_PER_CALL);

        let vault = self.vault.clone();
        let prepared = tokio::task::spawn_blocking(move || {
            let dir = copies_dir();
            sweep(&dir);
            raw.iter()
                .map(|r| {
                    let full = resolve(&vault, r)?;
                    // A picture that trips the decoder fails this call; it does not end HQ.
                    hq_panics::guarded(|| prepare(&full, &dir)).map(|p| (r.clone(), p))
                })
                .collect::<Result<Vec<_>>>()
        })
        .await??;

        let pictures: Vec<String> = prepared
            .iter()
            .map(|(_, p)| p.file.to_string_lossy().into_owned())
            .collect();
        let shown: Vec<Value> = prepared
            .iter()
            .map(|(path, p)| {
                json!({
                    "path": path,
                    "shown_size": format!("{}x{}", p.shown.0, p.shown.1),
                    "original_size": format!("{}x{}", p.original.0, p.original.1),
                })
            })
            .collect();
        let mut out = json!({
            "pictures": shown,
            "note": "The pictures come with this result, in this order, for you to look at.",
        });
        if skipped > 0 {
            out["skipped"] = json!(format!(
                "{skipped} more path(s) were not opened: {MAX_PER_CALL} a call. Ask again for them."
            ));
        }
        out[hq_tool_api::pictures::KEY] = json!(pictures);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_png(path: &Path, w: u32, h: u32) {
        let img = image::RgbaImage::from_fn(w, h, |x, y| {
            if (x / 8 + y / 8) % 2 == 0 {
                image::Rgba([20, 40, 200, 255])
            } else {
                image::Rgba([240, 240, 240, 128])
            }
        });
        img.save(path).unwrap();
    }

    fn vault() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[tokio::test]
    async fn a_big_slide_comes_back_scaled_with_its_file_under_the_pictures_key() {
        let v = vault();
        std::fs::create_dir_all(v.path().join("Exports")).unwrap();
        write_png(&v.path().join("Exports/slide-1.png"), 2560, 1440);
        let tool = LookAtImageTool::new(v.path().to_path_buf());
        let out = tool
            .execute(json!({"path": "Exports/slide-1.png"}))
            .await
            .unwrap();
        assert_eq!(out["pictures"][0]["original_size"], "2560x1440");
        assert_eq!(out["pictures"][0]["shown_size"], "1280x720");
        let file = out["_hq_pictures"][0].as_str().unwrap();
        assert!(Path::new(file).is_file());
        let copy = image::open(file).unwrap();
        assert_eq!((copy.width(), copy.height()), (1280, 720));
        assert!(
            !Path::new(file).starts_with(v.path()),
            "the copy stays out of the vault"
        );
    }

    #[tokio::test]
    async fn a_small_picture_is_not_scaled_up_and_four_a_call_is_the_most() {
        let v = vault();
        let mut paths = Vec::new();
        for i in 0..6 {
            let name = format!("p{i}.png");
            write_png(&v.path().join(&name), 100 + i, 50);
            paths.push(name);
        }
        let tool = LookAtImageTool::new(v.path().to_path_buf());
        let out = tool.execute(json!({"paths": paths})).await.unwrap();
        assert_eq!(out["pictures"].as_array().unwrap().len(), 4);
        assert_eq!(out["pictures"][0]["shown_size"], "100x50");
        assert!(out["skipped"].as_str().unwrap().contains("2 more"));
    }

    #[tokio::test]
    async fn private_folders_other_files_and_paths_outside_the_vault_are_refused() {
        let v = vault();
        std::fs::create_dir_all(v.path().join("_data")).unwrap();
        write_png(&v.path().join("_data/key.png"), 10, 10);
        std::fs::write(v.path().join("note.md"), "hello").unwrap();
        let outside = tempfile::tempdir().unwrap();
        write_png(&outside.path().join("o.png"), 10, 10);
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path().join("o.png"), v.path().join("link.png"))
            .unwrap();
        let tool = LookAtImageTool::new(v.path().to_path_buf());
        for bad in ["_data/key.png", "note.md", "../x.png", "missing.png"] {
            assert!(tool.execute(json!({"path": bad})).await.is_err(), "{bad}");
        }
        let abs = outside.path().join("o.png");
        assert!(
            tool.execute(json!({"path": abs.to_str().unwrap()}))
                .await
                .is_err()
        );
        #[cfg(unix)]
        assert!(tool.execute(json!({"path": "link.png"})).await.is_err());
    }

    /// A phone stores a portrait photo sideways and says so in EXIF, which the copy does not carry.
    #[tokio::test]
    async fn a_photo_stored_sideways_is_shown_upright() {
        let v = vault();
        let plain = v.path().join("plain.jpg");
        image::RgbImage::from_pixel(60, 40, image::Rgb([90, 120, 60]))
            .save(&plain)
            .unwrap();
        let mut jpeg = std::fs::read(&plain).unwrap();
        // APP1 with a one-entry TIFF directory: Orientation (0x0112) = 6, "rotate 90 clockwise".
        let exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let mut app1 = vec![0xFF, 0xE1];
        app1.extend(((exif.len() + 2) as u16).to_be_bytes());
        app1.extend(exif);
        jpeg.splice(2..2, app1);
        std::fs::write(v.path().join("sideways.jpg"), jpeg).unwrap();
        let tool = LookAtImageTool::new(v.path().to_path_buf());
        let out = tool
            .execute(json!({"paths": ["plain.jpg", "sideways.jpg"]}))
            .await
            .unwrap();
        assert_eq!(out["pictures"][0]["shown_size"], "60x40");
        assert_eq!(out["pictures"][1]["shown_size"], "40x60");
    }

    #[tokio::test]
    async fn a_picture_with_see_through_corners_is_put_on_white() {
        let v = vault();
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 0, 0, 0]));
        img.save(v.path().join("t.png")).unwrap();
        let tool = LookAtImageTool::new(v.path().to_path_buf());
        let out = tool.execute(json!({"path": "t.png"})).await.unwrap();
        let copy = image::open(out["_hq_pictures"][0].as_str().unwrap())
            .unwrap()
            .to_rgb8();
        assert_eq!(copy.get_pixel(0, 0).0, [255, 255, 255]);
    }

    /// Also when an older build left the folder or a copy open to other accounts.
    #[cfg(unix)]
    #[test]
    fn the_copies_are_the_owners_alone() {
        use std::os::unix::fs::PermissionsExt;
        let v = vault();
        let (src, dir) = (v.path().join("p.png"), v.path().join("copies"));
        write_png(&src, 20, 20);
        std::fs::create_dir(&dir).unwrap();
        let open = |p: &Path, mode| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        open(&dir, 0o755);
        let file = prepare(&src, &dir).unwrap().file;
        assert_eq!((mode(&dir), mode(&file)), (0o700, 0o600));
        open(&file, 0o644);
        assert_eq!(prepare(&src, &dir).unwrap().file, file);
        assert_eq!(mode(&file), 0o600);
    }

    #[tokio::test]
    async fn no_path_is_an_error() {
        let v = vault();
        let tool = LookAtImageTool::new(v.path().to_path_buf());
        assert!(tool.execute(json!({})).await.is_err());
    }
}
