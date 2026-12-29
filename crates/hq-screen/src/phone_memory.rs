//! What is remembered of each phone between requests, so a look or a tap makes as few trips to it
//! as it can: how big its screen is, and which of two ways of taking its picture is quicker here.

use std::collections::BTreeMap;
use std::io::Read;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use image::RgbImage;

/// How long a screen size is used before the phone is asked again. Turning the phone ends it sooner.
const SIZE_KEPT: Duration = Duration::from_secs(30);
/// Every so many pictures the slower way is timed again: a phone moves from a cable to Wi-Fi.
const AGAIN: u32 = 30;
/// Most bytes a packed picture may unpack to: more than any phone's screen.
const MAX_RAW: u64 = 80 * 1024 * 1024;

/// How a picture is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// The phone makes a PNG. Small to send, and slow to make on the phone.
    Png,
    /// The phone's own dots, packed lightly. Quick to make, and more to send.
    Packed,
}

#[derive(Default)]
struct Known {
    /// The size the phone gave, and when.
    size: Option<((u32, u32), Instant)>,
    /// How big the last picture was.
    pictured: Option<(u32, u32)>,
    /// How long each way has been taking.
    png: Option<Duration>,
    packed: Option<Duration>,
    /// This phone does not give its dots in a form read here.
    png_only: bool,
    taken: u32,
}

impl Known {
    fn way(&self) -> Way {
        if self.png_only {
            return Way::Png;
        }
        match (self.packed, self.png) {
            (None, _) => Way::Packed,
            (_, None) => Way::Png,
            (Some(packed), Some(png)) => {
                let (quick, other) = if packed <= png {
                    (Way::Packed, Way::Png)
                } else {
                    (Way::Png, Way::Packed)
                };
                if self.taken % AGAIN == AGAIN - 1 {
                    other
                } else {
                    quick
                }
            }
        }
    }

    fn took(&mut self, way: Way, took: Duration) {
        let kept = match way {
            Way::Png => &mut self.png,
            Way::Packed => &mut self.packed,
        };
        *kept = Some(kept.map_or(took, |was| (was * 3 + took) / 4));
        self.taken = self.taken.wrapping_add(1);
    }

    fn pictured(&mut self, size: (u32, u32)) {
        let turned = self
            .size
            .is_some_and(|((w, h), _)| (w > h) != (size.0 > size.1));
        if turned || self.pictured.is_some_and(|was| was != size) {
            self.size = None;
        }
        self.pictured = Some(size);
    }
}

static PHONES: Mutex<BTreeMap<String, Known>> = Mutex::new(BTreeMap::new());

fn with<T>(serial: &str, work: impl FnOnce(&mut Known) -> T) -> T {
    let mut phones = PHONES.lock().unwrap_or_else(|e| e.into_inner());
    work(phones.entry(serial.to_string()).or_default())
}

pub(crate) fn size(serial: &str) -> Option<(u32, u32)> {
    with(serial, |known| {
        known
            .size
            .filter(|(_, asked)| asked.elapsed() < SIZE_KEPT)
            .map(|(size, _)| size)
    })
}

pub(crate) fn keep_size(serial: &str, size: (u32, u32)) {
    with(serial, |known| known.size = Some((size, Instant::now())));
}

pub(crate) fn pictured(serial: &str, size: (u32, u32)) {
    with(serial, |known| known.pictured(size));
}

pub(crate) fn way(serial: &str) -> Way {
    with(serial, |known| known.way())
}

pub(crate) fn took(serial: &str, way: Way, took: Duration) {
    with(serial, |known| known.took(way, took));
}

pub(crate) fn png_only(serial: &str) {
    with(serial, |known| known.png_only = true);
}

/// The picture in what `screencap | gzip` printed: `screencap`'s own header (width, height, the
/// form of a dot and, from Android 9, the colour space), then four bytes a dot. `None` for
/// anything else, so the caller takes a PNG.
pub(crate) fn unpacked(packed: &[u8]) -> Option<RgbImage> {
    let mut bytes = Vec::new();
    flate2::read::GzDecoder::new(packed)
        .take(MAX_RAW)
        .read_to_end(&mut bytes)
        .ok()?;
    let word = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            bytes.get(at * 4..at * 4 + 4)?.try_into().ok()?,
        ))
    };
    let (width, height, form) = (word(0)?, word(1)?, word(2)?);
    let sane = |side: u32| (1..=16_384).contains(&side);
    // RGBA_8888 and RGBX_8888 only.
    if !sane(width) || !sane(height) || !matches!(form, 1 | 2) {
        return None;
    }
    let dots = (width as usize).checked_mul(height as usize)?;
    let header = bytes.len().checked_sub(dots.checked_mul(4)?)?;
    if header != 12 && header != 16 {
        return None;
    }
    let mut rgb = vec![0u8; dots * 3];
    let dots_in = bytes[header..].as_chunks::<4>().0;
    for (to, &[red, green, blue, _]) in rgb.as_chunks_mut::<3>().0.iter_mut().zip(dots_in) {
        *to = [red, green, blue];
    }
    RgbImage::from_raw(width, height, rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_quicker_way_is_used_and_the_other_is_tried_again_now_and_then() {
        let ms = Duration::from_millis;
        let mut known = Known::default();
        assert_eq!(known.way(), Way::Packed);
        known.took(Way::Packed, ms(100));
        assert_eq!(known.way(), Way::Png);
        known.took(Way::Png, ms(700));
        let mut others = 0;
        for _ in 0..AGAIN * 2 {
            let way = known.way();
            others += u32::from(way == Way::Png);
            known.took(way, if way == Way::Png { ms(700) } else { ms(100) });
        }
        assert_eq!(others, 2);
        // The link got slower, so the smaller picture is the quicker one now.
        for _ in 0..8 {
            known.took(Way::Packed, ms(2000));
        }
        assert_eq!(known.way(), Way::Png);
    }

    #[test]
    fn turning_the_phone_drops_the_size_it_gave() {
        let mut known = Known {
            size: Some(((1080, 2400), Instant::now())),
            ..Known::default()
        };
        known.pictured((1080, 2400));
        assert!(known.size.is_some());
        known.pictured((2400, 1080));
        assert!(known.size.is_none());
    }
}
