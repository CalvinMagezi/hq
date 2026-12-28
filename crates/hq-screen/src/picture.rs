//! A captured display, made small enough to send.

use std::sync::Mutex;

use base64::Engine;
use image::RgbImage;
use image::codecs::jpeg::JpegEncoder;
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

/// The picture no wider than `max_width`, or `None` when it already fits. Each dot of the result
/// is the average of what it covers, parts of dots included, so small words stay even. Written
/// here because `imageops::thumbnail` was the longest step of a look, and counts whole dots only.
pub(crate) fn shrink(image: &RgbImage, max_width: u32) -> Option<RgbImage> {
    let (w, h) = image.dimensions();
    if w <= max_width || max_width == 0 || h == 0 {
        return None;
    }
    let new_h = ((u64::from(h) * u64::from(max_width)) / u64::from(w)).max(1) as u32;
    Some(average_down(image, max_width, new_h))
}

/// [`shrink`] for a live view, which looks again and again at a screen that mostly has not
/// changed: telling that two captures are the same takes a few milliseconds, making the same
/// picture small again several times that.
pub(crate) fn shrink_again(captured: RgbImage, max_width: u32) -> RgbImage {
    /// The last capture made small, and what it became.
    static LAST: Mutex<Option<(RgbImage, RgbImage)>> = Mutex::new(None);
    if captured.width() <= max_width {
        return captured;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((full, small)) = last.as_ref()
        && small.width() == max_width
        && *full == captured
    {
        return small.clone();
    }
    let Some(small) = shrink(&captured, max_width) else {
        return captured;
    };
    *last = Some((captured, small.clone()));
    small
}

/// For each of `to` dots along a side of `from` dots (`to <= from`): the first dot it covers, and
/// how much of that one and each after it, in 64ths.
fn cover(from: usize, to: usize) -> Vec<(usize, Vec<u32>)> {
    (0..to)
        .map(|i| {
            // In units of one `to`th of a source dot, so everything stays whole.
            let (start, end) = (i * from, (i + 1) * from);
            let first = start / to;
            let parts = (first..=(end - 1) / to)
                .map(|dot| {
                    let covered = ((dot + 1) * to).min(end) - (dot * to).max(start);
                    ((covered * 64 + to / 2) / to) as u32
                })
                .collect();
            (first, parts)
        })
        .collect()
}

/// `image` made `width` by `height`, neither larger than it is. The sums fit a `u32` up to a side
/// made sixty times smaller, more than any screen here is.
fn average_down(image: &RgbImage, width: u32, height: u32) -> RgbImage {
    let row = image.width() as usize * 3;
    let across = cover(image.width() as usize, width as usize);
    let down = cover(image.height() as usize, height as usize);
    let mut out = RgbImage::new(width, height);
    let mut sums = vec![0u32; row];
    for (line, (top, rows)) in out.chunks_exact_mut(width as usize * 3).zip(&down) {
        sums.fill(0);
        for (source, &part) in image.as_raw()[top * row..].chunks_exact(row).zip(rows) {
            for (sum, &value) in sums.iter_mut().zip(source) {
                *sum += u32::from(value) * part;
            }
        }
        let tall: u32 = rows.iter().sum();
        for (dot, (left, parts)) in line.as_chunks_mut::<3>().0.iter_mut().zip(&across) {
            let mut total = [0u32; 3];
            let mut wide = 0;
            for (sum, &part) in sums[left * 3..].as_chunks::<3>().0.iter().zip(parts) {
                total = [0, 1, 2].map(|c| total[c] + sum[c] * part);
                wide += part;
            }
            let area = wide * tall;
            *dot = total.map(|t| ((t + area / 2) / area) as u8);
        }
    }
    out
}

/// The pixels of a capture a screen made as a JPEG. A screen that has not changed is captured as
/// the same JPEG again and again while a live view waits on it, and reading it is then the longest
/// step of a look, so the last one read is kept.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn read_capture(jpeg: &[u8]) -> Result<RgbImage, image::ImageError> {
    static LAST: Mutex<Option<([u8; 32], RgbImage)>> = Mutex::new(None);
    let same_as = picture_bytes(jpeg);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((kept, image)) = last.as_ref()
        && *kept == same_as
    {
        return Ok(image.clone());
    }
    let image = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)?.into_rgb8();
    *last = Some((same_as, image.clone()));
    Ok(image)
}

/// A JPEG by what draws it: the notes a camera app adds (the `APPn` and comment parts, where the
/// time of a capture goes) are left out.
#[cfg(any(target_os = "macos", test))]
fn picture_bytes(jpeg: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    let mut at = 2.min(jpeg.len());
    // Each part before the picture itself (`ffda`) says how long it is.
    while let Some(&[0xff, kind, high, low]) = jpeg.get(at..at + 4)
        && kind != 0xda
    {
        let end = at + 2 + usize::from(u16::from_be_bytes([high, low]));
        let Some(part) = jpeg.get(at..end) else {
            break;
        };
        if !matches!(kind, 0xe0..=0xef | 0xfe) {
            hash.update(part);
        }
        at = end;
    }
    hash.update(&jpeg[at..]);
    hash.finalize().into()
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

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn shrinking_counts_the_part_of_each_dot_it_covers() {
        // Three dots into two: the middle one is shared by both.
        let row = RgbImage::from_fn(3, 1, |x, _| Rgb([[0, 90, 240][x as usize]; 3]));
        let small = shrink(&row, 2).unwrap();
        assert_eq!(small.dimensions(), (2, 1));
        assert_eq!(small.get_pixel(0, 0).0, [30; 3]);
        assert_eq!(small.get_pixel(1, 0).0, [190; 3]);
    }

    #[test]
    fn a_live_look_reuses_the_small_picture_only_of_the_same_capture() {
        let flat = |shade| RgbImage::from_pixel(640, 400, Rgb([shade; 3]));
        assert_eq!(shrink_again(flat(1), 320).get_pixel(0, 0).0, [1; 3]);
        assert_eq!(shrink_again(flat(1), 320).get_pixel(0, 0).0, [1; 3]);
        assert_eq!(shrink_again(flat(2), 320).get_pixel(0, 0).0, [2; 3]);
        assert_eq!(shrink_again(flat(2), 400).dimensions(), (400, 250));
        assert_eq!(shrink_again(flat(2), 800).dimensions(), (640, 400));
    }

    #[test]
    fn shrinking_keeps_the_shape_and_a_flat_colour() {
        let flat = RgbImage::from_pixel(2940, 1912, Rgb([7, 130, 255]));
        let small = shrink(&flat, 1600).unwrap();
        assert_eq!(small.dimensions(), (1600, 1040));
        assert!(small.pixels().all(|p| p.0 == [7, 130, 255]));
        assert!(shrink(&flat, 2940).is_none());
        // A sliver still has a line.
        assert_eq!(shrink(&RgbImage::new(4000, 2), 320).unwrap().height(), 1);
    }

    #[test]
    fn the_same_picture_taken_later_reads_as_the_same() {
        let shot = |shade: u8| {
            let image = RgbImage::from_pixel(32, 16, Rgb([shade; 3]));
            jpeg(&image, 80).unwrap()
        };
        let first = shot(10);
        // The same picture with a note of when it was taken, straight after the start.
        let mut later = first[..2].to_vec();
        later.extend_from_slice(&[0xff, 0xe1, 0x00, 0x06, b'1', b'2', b'0', b'0']);
        later.extend_from_slice(&first[2..]);
        assert_eq!(picture_bytes(&first), picture_bytes(&later));
        assert_ne!(picture_bytes(&first), picture_bytes(&shot(200)));
        assert_eq!(read_capture(&first).unwrap(), read_capture(&later).unwrap());
        assert_eq!(read_capture(&shot(200)).unwrap().get_pixel(3, 3).0[0], 200);
        assert!(read_capture(b"no picture").is_err());
        assert!(read_capture(&[]).is_err());
    }
}
