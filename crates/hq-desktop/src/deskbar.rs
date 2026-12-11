//! The desk bar: a small panel summoned from anywhere with Option-Space. Here is what is decided
//! without a window: where it sits, which address it may show, and the one thing its page may ask
//! of the app. The shell (`apps/desktop/src-tauri/src/deskbar.rs`) only makes the window and the
//! hotkey. What the bar may do is in `docs/security/DESKTOP.md`, "The desk bar".

use crate::window::main_page_allowed;
use crate::window_place::Rect;
use reqwest::Url;

/// The one page of HQ's web app the bar shows.
pub const PATH: &str = "/bar";
/// The label of the bar's window.
pub const LABEL: &str = "deskbar";
/// The app menu's item for the bar. The menu shows the key; the hotkey itself is registered in the
/// shell. `Alt+Space` is Option-Space in Tauri's spelling.
pub const MENU_ID: &str = "hq_desk_bar";
pub const MENU_LABEL: &str = "Show desk bar";
pub const MENU_ACCELERATOR: &str = "Alt+Space";
/// The panel's size in logical pixels.
pub const SIZE: (f64, f64) = (680.0, 190.0);
/// Where the panel's top sits on the screen, as a share of the room above it: a quarter of the
/// way down, so it reads as upper-middle and leaves the screen's centre free.
const TOP_SHARE: f64 = 0.25;
/// What the page navigates to when it asks the app to hide the bar (Esc, or after a send). The move
/// is never followed; the shell sees it, refuses it and hides the window.
pub const HIDE_ADDRESS: &str = "hq-desktop://deskbar-hide";

/// Where the panel goes on `screen`: centred across, a quarter of the spare height down, and always
/// wholly on the screen even when the screen is smaller than the panel.
pub fn place_on(screen: Rect, size: (f64, f64)) -> Rect {
    let w = size.0.min(screen.w);
    let h = size.1.min(screen.h);
    Rect {
        x: screen.x + (screen.w - w) / 2.0,
        y: screen.y + (screen.h - h) * TOP_SHARE,
        w,
        h,
    }
}

/// The screen holding the point (the mouse), else the first one, else none. A point on a shared
/// edge belongs to the screen on its right or below.
pub fn screen_at(screens: &[Rect], x: f64, y: f64) -> Option<Rect> {
    screens
        .iter()
        .find(|s| x >= s.x && x < s.x + s.w && y >= s.y && y < s.y + s.h)
        .or(screens.first())
        .copied()
}

/// What the bar's window may navigate to: its own page on the proxy's origin, with or without the
/// sign-in fragment, and nothing else. Every other page of HQ is refused, so a link in the page
/// cannot turn the bar into a second browser.
pub fn navigation_allowed(url: &str, origin: &str) -> bool {
    main_page_allowed(url, origin) && Url::parse(url).is_ok_and(|u| u.path() == PATH)
}

/// Whether the page asked to be hidden.
pub fn is_hide_request(url: &str) -> bool {
    url == HIDE_ADDRESS
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: &str = "http://127.0.0.1:47474";
    const MAIN: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1512.0,
        h: 982.0,
    };
    const RIGHT: Rect = Rect {
        x: 1512.0,
        y: -200.0,
        w: 1920.0,
        h: 1080.0,
    };

    #[test]
    fn the_panel_is_centred_across_and_in_the_upper_middle() {
        let r = place_on(MAIN, SIZE);
        assert_eq!((r.w, r.h), SIZE);
        assert_eq!(r.x, (1512.0 - 680.0) / 2.0);
        assert_eq!(r.y, (982.0 - 190.0) * TOP_SHARE);
        assert!(r.y < MAIN.h / 2.0 - r.h, "above the middle of the screen");
    }

    #[test]
    fn a_screen_that_does_not_start_at_the_origin_moves_the_panel_with_it() {
        let r = place_on(RIGHT, SIZE);
        assert_eq!(r.x, 1512.0 + (1920.0 - 680.0) / 2.0);
        assert_eq!(r.y, -200.0 + (1080.0 - 190.0) * TOP_SHARE);
    }

    #[test]
    fn a_screen_smaller_than_the_panel_gets_a_panel_that_fits() {
        let tiny = Rect {
            x: 10.0,
            y: 20.0,
            w: 400.0,
            h: 100.0,
        };
        let r = place_on(tiny, SIZE);
        assert_eq!(
            r,
            Rect {
                x: 10.0,
                y: 20.0,
                w: 400.0,
                h: 100.0
            }
        );
    }

    #[test]
    fn the_screen_with_the_mouse_is_the_one_used() {
        let screens = [MAIN, RIGHT];
        assert_eq!(screen_at(&screens, 100.0, 100.0), Some(MAIN));
        assert_eq!(screen_at(&screens, 2000.0, 0.0), Some(RIGHT));
        // The shared edge belongs to the screen on its right.
        assert_eq!(screen_at(&screens, 1512.0, 10.0), Some(RIGHT));
        // A point on no screen falls back to the first; no screens, none.
        assert_eq!(screen_at(&screens, -5000.0, -5000.0), Some(MAIN));
        assert_eq!(screen_at(&[], 0.0, 0.0), None);
    }

    #[test]
    fn the_bar_may_show_only_its_own_page_of_the_proxy() {
        assert!(navigation_allowed("http://127.0.0.1:47474/bar", ORIGIN));
        assert!(navigation_allowed(
            "http://127.0.0.1:47474/bar#token=x",
            ORIGIN
        ));
        for refused in [
            "http://127.0.0.1:47474/",
            "http://127.0.0.1:47474/chat",
            "http://127.0.0.1:47474/bar/more",
            "http://127.0.0.1:47474/settings/devices",
            "http://127.0.0.1:47475/bar",
            "https://127.0.0.1:47474/bar",
            "http://example.com/bar",
            "hq-desktop://open?path=/tmp/x",
            "not a url",
        ] {
            assert!(!navigation_allowed(refused, ORIGIN), "{refused}");
        }
    }

    #[test]
    fn the_menu_item_shows_option_space_and_no_other_item_takes_it() {
        assert_eq!(MENU_ACCELERATOR, "Alt+Space");
        assert_eq!(MENU_LABEL, "Show desk bar");
        let taken = crate::menu::sections()
            .into_iter()
            .flat_map(|s| s.items)
            .any(|i| i.accelerator == MENU_ACCELERATOR || i.id == MENU_ID);
        assert!(!taken, "another menu item uses the desk bar's key or id");
    }

    #[test]
    fn only_the_exact_hide_address_hides() {
        assert!(is_hide_request(HIDE_ADDRESS));
        assert!(!is_hide_request("hq-desktop://deskbar-hide?x=1"));
        assert!(!is_hide_request("hq-desktop://open?path=/tmp/x"));
    }
}
