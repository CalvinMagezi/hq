//! Where the window was, so it opens there again: its size and place on screen, whether it was
//! full screen or zoomed, and which page covered the stage (Chat, Needs you, Notes, This computer).
//! Kept in `~/.hq/desktop/window.json`. A relaunch after an update, a quit or a crash comes back the
//! same; a place on a screen that is no longer attached falls back to the middle of the main one.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// How much of the window's top edge must be on a screen for the saved place to be used: enough
/// to grab the title bar.
const GRAB: f64 = 40.0;

/// A box in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Place {
    /// The last place it had as an ordinary window (not full screen, not zoomed).
    #[serde(default)]
    pub frame: Option<Rect>,
    #[serde(default)]
    pub fullscreen: bool,
    #[serde(default)]
    pub maximized: bool,
    /// The covering page by `workspace::View::name`; none or `terminals` is the Terminals page.
    #[serde(default)]
    pub view: Option<String>,
    /// The page zoom of HQ's web view (1.0 is actual size), kept so a relaunch looks the same.
    #[serde(default)]
    pub zoom: Option<f64>,
}

pub fn path(desktop_dir: &Path) -> PathBuf {
    desktop_dir.join("window.json")
}

pub fn load(path: &Path) -> Place {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Writes through a file beside it and one rename, so a crash mid-write leaves the old place.
pub fn save(path: &Path, place: &Place) -> std::io::Result<()> {
    let body = serde_json::to_vec_pretty(place).map_err(std::io::Error::other)?;
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}

/// The saved frame, made to fit the screens attached now: no smaller than `min`, no larger than the
/// screen its title bar is on, and moved fully onto that screen. None when its title bar is on no
/// screen (the window then opens in the middle of the main screen at the usual size).
pub fn fit(frame: Rect, screens: &[Rect], min: (f64, f64)) -> Option<Rect> {
    if !(frame.x.is_finite() && frame.y.is_finite() && frame.w.is_finite() && frame.h.is_finite()) {
        return None;
    }
    let bar = Rect {
        x: frame.x,
        y: frame.y,
        w: frame.w,
        h: GRAB.min(frame.h.max(1.0)),
    };
    let screen = screens
        .iter()
        .filter(|s| overlap(&bar, s) >= GRAB * GRAB.min(frame.w))
        .max_by(|a, b| overlap(&bar, a).total_cmp(&overlap(&bar, b)))?;
    let w = frame.w.max(min.0).min(screen.w);
    let h = frame.h.max(min.1).min(screen.h);
    let x = frame.x.clamp(screen.x, screen.x + screen.w - w);
    let y = frame.y.clamp(screen.y, screen.y + screen.h - h);
    Some(Rect { x, y, w, h })
}

fn overlap(a: &Rect, b: &Rect) -> f64 {
    let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    if w <= 0.0 || h <= 0.0 { 0.0 } else { w * h }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1512.0,
        h: 982.0,
    };
    const LEFT: Rect = Rect {
        x: -1920.0,
        y: 0.0,
        w: 1920.0,
        h: 1080.0,
    };
    const MIN: (f64, f64) = (760.0, 480.0);

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn a_place_on_an_attached_screen_is_kept() {
        let f = r(100.0, 60.0, 1200.0, 800.0);
        assert_eq!(fit(f, &[MAIN], MIN), Some(f));
        let on_left = r(-1800.0, 40.0, 1400.0, 900.0);
        assert_eq!(fit(on_left, &[MAIN, LEFT], MIN), Some(on_left));
    }

    #[test]
    fn a_place_on_a_screen_that_is_gone_falls_back() {
        assert_eq!(fit(r(-1800.0, 40.0, 1400.0, 900.0), &[MAIN], MIN), None);
        assert_eq!(fit(r(f64::NAN, 0.0, 1.0, 1.0), &[MAIN], MIN), None);
    }

    #[test]
    fn a_window_too_big_or_hanging_off_is_brought_on_screen() {
        let got = fit(r(1000.0, 500.0, 2400.0, 1400.0), &[MAIN], MIN).unwrap();
        assert_eq!(got, MAIN);
        let got = fit(r(900.0, 300.0, 1000.0, 800.0), &[MAIN], MIN).unwrap();
        assert_eq!(got, r(512.0, 182.0, 1000.0, 800.0));
        let tiny = fit(r(10.0, 10.0, 100.0, 100.0), &[MAIN], MIN).unwrap();
        assert_eq!((tiny.w, tiny.h), MIN);
    }

    #[test]
    fn it_reads_back_what_it_wrote_and_survives_junk() {
        let dir = tempfile::tempdir().unwrap();
        let p = path(dir.path());
        assert_eq!(load(&p), Place::default());
        let place = Place {
            frame: Some(r(1.0, 2.0, 900.0, 700.0)),
            fullscreen: true,
            maximized: false,
            view: Some("web:/chat".into()),
            zoom: Some(1.2),
        };
        save(&p, &place).unwrap();
        assert_eq!(load(&p), place);
        std::fs::write(&p, "{not json").unwrap();
        assert_eq!(load(&p), Place::default());
        std::fs::write(&p, r#"{"view":"hub"}"#).unwrap();
        assert_eq!(load(&p).view.as_deref(), Some("hub"));
        // A file from before zoom existed has none.
        assert_eq!(load(&p).zoom, None);
    }
}
