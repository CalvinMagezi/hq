//! The live view: the same look, but it sends only the parts that changed since the picture the
//! caller has, and holds its answer until something does. A still screen costs next to nothing,
//! and a blinking cursor costs a small square, not the whole screen again.
//!
//! The last few pictures sent are kept in memory for a minute to compare against. Nothing is
//! written down.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use image::{RgbImage, imageops};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Fail, picture};

/// Longest a look waits for a change.
const MAX_WAIT: Duration = Duration::from_secs(8);
/// How long it rests between two looks while it waits.
const BETWEEN: Duration = Duration::from_millis(120);
/// The screen is compared in squares this big.
const SQUARE: u32 = 64;
/// How far a colour may be off and still count as the same.
const NOISE: u8 = 6;
/// Pictures kept to compare against, and for how long.
const KEPT: usize = 4;
const KEEP_FOR: Duration = Duration::from_secs(60);

struct Sent {
    etag: String,
    image: RgbImage,
    at: Instant,
}

static SENT: Mutex<Vec<Sent>> = Mutex::new(Vec::new());

fn sent() -> std::sync::MutexGuard<'static, Vec<Sent>> {
    SENT.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn asked(params: &Value) -> bool {
    params.get("patches").and_then(Value::as_bool) == Some(true)
}

/// Runs `look` until it has something new or the caller's `wait_ms` is over. `look` takes and lets
/// go of the screen each time, so clicks and keys get in between.
pub(crate) fn waiting(
    method: &str,
    params: &Value,
    mut look: impl FnMut() -> Result<Value, Fail>,
) -> Result<Value, Fail> {
    let wait = params
        .get("wait_ms")
        .and_then(Value::as_u64)
        .filter(|_| method == "screen.look" && asked(params))
        .map_or(Duration::ZERO, |ms| Duration::from_millis(ms).min(MAX_WAIT));
    let until = Instant::now() + wait;
    loop {
        let out = look()?;
        let still = out.get("unchanged").and_then(Value::as_bool) == Some(true);
        if !still || Instant::now() >= until {
            return Ok(out);
        }
        std::thread::sleep(BETWEEN);
    }
}

/// A rectangle of the picture: left, top, width, height.
type Area = (u32, u32, u32, u32);

fn differs(a: &RgbImage, b: &RgbImage, (x, y, w, h): Area) -> bool {
    let row = a.width() as usize * 3;
    (y..y + h).any(|line| {
        let from = line as usize * row + x as usize * 3;
        let to = from + w as usize * 3;
        a.as_raw()[from..to]
            .iter()
            .zip(&b.as_raw()[from..to])
            .any(|(a, b)| a.abs_diff(*b) > NOISE)
    })
}

/// The changed squares, joined along each row, and with the row above when they line up.
pub(crate) fn changed(before: &RgbImage, now: &RgbImage) -> Vec<Area> {
    let (width, height) = now.dimensions();
    let mut out: Vec<Area> = Vec::new();
    for y in (0..height).step_by(SQUARE as usize) {
        let h = SQUARE.min(height - y);
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for x in (0..width).step_by(SQUARE as usize) {
            let w = SQUARE.min(width - x);
            if !differs(before, now, (x, y, w, h)) {
                continue;
            }
            match runs.last_mut() {
                Some((from, len)) if *from + *len == x => *len += w,
                _ => runs.push((x, w)),
            }
        }
        for (x, w) in runs {
            match out
                .iter_mut()
                .find(|a| a.0 == x && a.2 == w && a.1 + a.3 == y)
            {
                Some(above) => above.3 += h,
                None => out.push((x, y, w, h)),
            }
        }
    }
    out
}

fn name_of(image: &RgbImage, quality: u8) -> String {
    let mut hash = Sha256::new();
    hash.update(image.width().to_le_bytes());
    hash.update([quality]);
    hash.update(image.as_raw());
    format!("l{}", hex::encode(&hash.finalize()[..16]))
}

fn keep(etag: &str, image: RgbImage) {
    let mut sent = sent();
    sent.retain(|s| s.etag != etag && s.at.elapsed() < KEEP_FOR);
    if sent.len() >= KEPT {
        sent.remove(0);
    }
    sent.push(Sent {
        etag: etag.to_string(),
        image,
        at: Instant::now(),
    });
}

/// The changed parts as pictures, when they are clearly less to send than the whole.
fn patches(before: &RgbImage, now: &RgbImage, quality: u8) -> Result<Option<Vec<Value>>, Fail> {
    let areas = changed(before, now);
    let pixels = |(_, _, w, h): &Area| u64::from(*w) * u64::from(*h);
    let whole = u64::from(now.width()) * u64::from(now.height());
    if areas.iter().map(pixels).sum::<u64>() * 2 > whole {
        return Ok(None);
    }
    let mut out = Vec::with_capacity(areas.len());
    let mut bytes = 0;
    for (x, y, w, h) in areas {
        let part = imageops::crop_imm(now, x, y, w, h).to_image();
        let jpeg = picture::jpeg(&part, quality)?;
        bytes += jpeg.len();
        if bytes > picture::MAX_JPEG_BYTES {
            return Ok(None);
        }
        let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
        out.push(json!({ "x": x, "y": y, "jpeg_b64": data }));
    }
    Ok(Some(out))
}

/// What to tell a caller that has the picture named `since`, when the screen now looks like
/// `image` (already at the size it asked for).
pub(crate) fn answer(image: RgbImage, quality: u8, since: Option<&str>) -> Result<Value, Fail> {
    let (width, height) = image.dimensions();
    let etag = name_of(&image, quality);
    let still = |etag: &str| {
        Ok(json!({
            "live": true, "width": width, "height": height, "etag": etag, "unchanged": true,
        }))
    };
    if since == Some(etag.as_str()) {
        return still(&etag);
    }
    let found = since.and_then(|since| {
        sent()
            .iter()
            .find(|s| s.etag == since && s.image.dimensions() == image.dimensions())
            .map(|s| patches(&s.image, &image, quality))
    });
    if let Some(found) = found.transpose()?.flatten() {
        // Only noise: the caller's picture stands, and stays the one compared against.
        if found.is_empty()
            && let Some(since) = since
        {
            return still(since);
        }
        keep(&etag, image);
        return Ok(json!({
            "live": true, "width": width, "height": height, "etag": etag, "unchanged": false,
            "patches": found,
        }));
    }
    let shot = picture::picture(image.clone(), width, quality, None)?;
    // A picture made smaller to fit cannot be compared with the next one.
    if (shot.width, shot.height) == (width, height) {
        keep(&etag, image);
    }
    Ok(json!({
        "live": true, "width": shot.width, "height": shot.height, "etag": etag, "unchanged": false,
        "jpeg_b64": shot.jpeg_b64,
    }))
}
