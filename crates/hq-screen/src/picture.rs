//! A captured display, made small enough to send.

use base64::Engine;
use image::RgbImage;
use image::codecs::jpeg::JpegEncoder;
use image::imageops;
use sha2::{Digest, Sha256};

use crate::Fail;

pub(crate) const DEFAULT_WIDTH: u32 = 1600;
pub(crate) const MIN_WIDTH: u32 = 320;
pub(crate) const MAX_WIDTH: u32 = 2560;
pub(crate) const DEFAULT_QUALITY: u8 = 60;
/// Largest JPEG sent. As base64 in a reply line it stays under the host's and the gate's limits.
pub(crate) const MAX_JPEG_BYTES: usize = 600_000;

pub(crate) struct Picture {
    pub width: u32,
    pub height: u32,
    pub etag: String,
    /// `None` when the caller already has this picture.
    pub jpeg_b64: Option<String>,
}

pub(crate) fn shrink(image: &RgbImage, max_width: u32) -> Option<RgbImage> {
    let (w, h) = image.dimensions();
    if w <= max_width {
        return None;
    }
    let new_h = ((u64::from(h) * u64::from(max_width)) / u64::from(w)).max(1) as u32;
    Some(imageops::thumbnail(image, max_width, new_h))
}

pub(crate) fn jpeg(image: &RgbImage, quality: u8) -> Result<Vec<u8>, Fail> {
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(image)
        .map_err(|e| {
            (
                "capture_failed",
                format!("could not encode the picture: {e}"),
            )
        })?;
    Ok(out)
}

/// Takes a JPEG made elsewhere, `width` by `height` pixels.
pub(crate) fn ready(
    jpeg: &[u8],
    width: u32,
    height: u32,
    since: Option<&str>,
) -> Result<Picture, Fail> {
    if !jpeg.starts_with(&[0xff, 0xd8]) || jpeg.len() > MAX_JPEG_BYTES {
        return Err(("capture_failed", "the picture could not be used".into()));
    }
    let etag = hex::encode(&Sha256::digest(jpeg)[..16]);
    let jpeg_b64 = (since != Some(etag.as_str()))
        .then(|| base64::engine::general_purpose::STANDARD.encode(jpeg));
    Ok(Picture {
        width,
        height,
        etag,
        jpeg_b64,
    })
}

pub(crate) fn picture(
    captured: RgbImage,
    max_width: u32,
    quality: u8,
    since: Option<&str>,
) -> Result<Picture, Fail> {
    let small = shrink(&captured, max_width).unwrap_or(captured);
    let mut hash = Sha256::new();
    hash.update(small.width().to_le_bytes());
    hash.update([quality]);
    hash.update(small.as_raw());
    let etag = hex::encode(&hash.finalize()[..16]);
    if since == Some(etag.as_str()) {
        return Ok(Picture {
            width: small.width(),
            height: small.height(),
            etag,
            jpeg_b64: None,
        });
    }
    let mut image = small;
    let mut quality = quality;
    let mut bytes = jpeg(&image, quality)?;
    // A busy screen: give up sharpness first, then size.
    while bytes.len() > MAX_JPEG_BYTES {
        if quality > 40 {
            quality = 40;
        } else {
            match shrink(&image, image.width() * 3 / 4) {
                Some(smaller) if smaller.width() >= MIN_WIDTH => image = smaller,
                _ => return Err(("capture_failed", "the picture is too large to send".into())),
            }
        }
        bytes = jpeg(&image, quality)?;
    }
    Ok(Picture {
        width: image.width(),
        height: image.height(),
        etag,
        jpeg_b64: Some(base64::engine::general_purpose::STANDARD.encode(bytes)),
    })
}
