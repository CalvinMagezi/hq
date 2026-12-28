//! A click by position was chosen from a picture, and the screen can move before it lands: a page
//! finishes loading, a dialog opens. So before the first step of a call points at a place, HQ
//! looks again, and if that spot is not what it was, nothing is clicked. The look carries the last
//! picture's tag, so a screen that has not changed costs no picture over the network.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use image::RgbImage;
use image::imageops::FilterType;
use serde_json::Value;

/// The width both pictures are compared at.
const WIDTH: u32 = 320;
/// The side of the square around the target that is compared, as a share of the width.
const AROUND: f64 = 0.12;
/// Over this share of the square's pixels changed, it is not the same spot. A text cursor changes
/// less than one in a hundred.
const CHANGED: f64 = 0.04;

#[derive(Clone)]
pub(super) struct Shown {
    /// The computer's tag for the picture, when it sends one.
    pub etag: Option<String>,
    display: Option<u64>,
    /// The app the picture was limited to: another one is another picture.
    app: String,
    picture: RgbImage,
    /// Where a click was last held back, so the same one is not held back twice: a video under it
    /// would never hold still.
    warned: Option<(f64, f64)>,
}

/// The last picture each caller was shown of each screen: (who, seat).
static SHOWN: LazyLock<Mutex<HashMap<(String, String), Shown>>> = LazyLock::new(Default::default);

fn shown() -> std::sync::MutexGuard<'static, HashMap<(String, String), Shown>> {
    SHOWN.lock().unwrap_or_else(|e| e.into_inner())
}

fn small(jpeg: &[u8]) -> Option<RgbImage> {
    let full = image::load_from_memory(jpeg).ok()?.into_rgb8();
    let height = (full.height() * WIDTH / full.width().max(1)).max(1);
    Some(image::imageops::resize(
        &full,
        WIDTH,
        height,
        FilterType::Triangle,
    ))
}

/// Notes the picture `who` has just been given of `seat`.
pub(super) fn remember(who: &str, seat: &str, args: &Value, etag: Option<&str>, jpeg: &[u8]) {
    let key = (who.to_string(), seat.to_string());
    let mut shown = shown();
    let warned = shown.get(&key).and_then(|s| s.warned);
    match small(jpeg) {
        Some(picture) => {
            shown.insert(
                key,
                Shown {
                    etag: etag.map(str::to_string),
                    display: args.get("display").and_then(Value::as_u64),
                    app: super::app::app_of(args),
                    picture,
                    warned,
                },
            );
        }
        None => {
            shown.remove(&key);
        }
    }
}

/// Where a step points, for the ones that act on whatever is there.
fn target_of(step: &Value) -> Option<(f64, f64)> {
    matches!(step["type"].as_str()?, "click" | "drag" | "scroll")
        .then(|| Some((step["x"].as_f64()?, step["y"].as_f64()?)))?
}

fn near((ax, ay): (f64, f64), (bx, by): (f64, f64)) -> bool {
    (ax - bx).abs() <= AROUND / 2.0 && (ay - by).abs() <= AROUND / 2.0
}

/// What to check before these steps: the picture they were chosen from and the place the first one
/// points at. `None` when there is nothing to compare with.
pub(super) fn to_check(who: &str, seat: &str, args: &Value) -> Option<(Shown, (f64, f64))> {
    let at = target_of(args["actions"].get(0)?)?;
    let mut shown = shown();
    let seen = shown.get_mut(&(who.to_string(), seat.to_string()))?;
    if seen.display != args.get("display").and_then(Value::as_u64)
        || seen.app != super::app::app_of(args)
    {
        return None;
    }
    if seen.warned.take().is_some_and(|before| near(before, at)) {
        return None;
    }
    Some((seen.clone(), at))
}

/// Whether the spot at `at` differs between what was shown and this picture. When it does, that is
/// noted, and the next click there goes through.
pub(super) fn moved(who: &str, seat: &str, seen: &Shown, at: (f64, f64), jpeg: &[u8]) -> bool {
    let Some(now) = small(jpeg) else {
        return false;
    };
    let changed = differs(&seen.picture, &now, at);
    if changed && let Some(kept) = shown().get_mut(&(who.to_string(), seat.to_string())) {
        kept.warned = Some(at);
    }
    changed
}

fn differs(before: &RgbImage, after: &RgbImage, (x, y): (f64, f64)) -> bool {
    if before.dimensions() != after.dimensions() {
        return true;
    }
    let (width, height) = before.dimensions();
    let side = (f64::from(width) * AROUND) as u32;
    let from = |centre: f64, size: u32| {
        ((centre * f64::from(size)) as u32)
            .saturating_sub(side / 2)
            .min(size.saturating_sub(side))
    };
    let (left, top) = (from(x, width), from(y, height));
    let (mut all, mut changed) = (0u32, 0u32);
    for py in top..(top + side).min(height) {
        for px in left..(left + side).min(width) {
            all += 1;
            let (a, b) = (before.get_pixel(px, py), after.get_pixel(px, py));
            if a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > 48) {
                changed += 1;
            }
        }
    }
    f64::from(changed) > f64::from(all) * CHANGED
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn blank() -> RgbImage {
        RgbImage::from_pixel(320, 200, image::Rgb([240, 240, 240]))
    }

    fn painted(left: u32, top: u32, width: u32, height: u32) -> RgbImage {
        let mut picture = blank();
        for y in top..top + height {
            for x in left..left + width {
                picture.put_pixel(x, y, image::Rgb([20, 20, 20]));
            }
        }
        picture
    }

    #[test]
    fn only_a_change_where_the_click_lands_counts() {
        // A dialog over the middle, a text cursor, and a change in the far corner.
        assert!(differs(&blank(), &painted(130, 80, 60, 40), (0.5, 0.5)));
        assert!(!differs(&blank(), &painted(160, 100, 1, 8), (0.5, 0.5)));
        assert!(!differs(&blank(), &painted(0, 0, 40, 30), (0.5, 0.5)));
        // At an edge the square is moved inside, not cut.
        assert!(differs(&blank(), &painted(300, 180, 20, 20), (1.0, 1.0)));
    }

    #[test]
    fn only_steps_that_point_at_a_place_are_checked() {
        assert_eq!(
            target_of(&json!({"type": "click", "x": 0.1, "y": 0.2})),
            Some((0.1, 0.2))
        );
        for step in [
            json!({"type": "key", "key": "tab"}),
            json!({"type": "press", "name": "OK"}),
            json!({"type": "wait", "seconds": 1}),
            json!({"type": "scroll", "dy": 3}),
        ] {
            assert_eq!(target_of(&step), None, "{step}");
        }
    }
}
