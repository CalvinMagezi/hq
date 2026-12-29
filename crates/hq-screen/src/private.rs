//! Password managers and authenticator apps on a computer. HQ is kept out of them, as it is on a
//! phone: their windows are blacked out of every picture that is not the owner's own, HQ cannot
//! click into them, and while one is in front it can neither type nor read the screen by name.
//! The owner's own Screen page sees everything. Only windows are covered: a browser extension's
//! popup, or a password page in a browser, is part of the browser's window.

use image::{Rgb, RgbImage};

use crate::{Display, Fail};

/// One window on the screen, in the same coordinates as [`Display`].
#[derive(Debug, Clone, Default)]
pub(crate) struct Window {
    /// The app it belongs to, as the computer names it.
    pub app: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// An ordinary app window that hides what is behind it. Menus, docks and see-through
    /// overlays are not.
    pub solid: bool,
    /// It has the keyboard, where the computer says which one does.
    pub focused: bool,
    /// It paints over what is behind it, ordinary window or not: a picture of one app
    /// ([`crate::only`]) hides it, and a click there does not reach that app.
    pub covers: bool,
    /// The computer's own number for the window.
    pub id: u64,
    /// The process that owns it, where the computer says.
    pub pid: u32,
}

/// Names that mean it wherever they appear in an app's name, letters and digits only.
const HOLDS: &[&str] = &[
    "1password",
    "bitwarden",
    "keepass",
    "keychainaccess",
    "dashlane",
    "lastpass",
    "protonpass",
    "nordpass",
    "keeperpassword",
    "enpass",
    "authenticator",
    "authy",
    "yubioath",
    "seahorse",
    "kwalletmanager",
    "gnomeworldsecrets",
    // The Windows Security box that asks for a password or PIN.
    "credentialuibroker",
];
/// Names that mean it only when they are the whole name.
const IS: &[&str] = &["passwords", "secrets"];

/// Smaller than this, a window is a menu bar icon or a badge: nothing gets typed into it.
const TYPABLE: u32 = 100;

pub(crate) fn is_private(app: &str) -> bool {
    let name: String = app
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    IS.contains(&name.as_str()) || HOLDS.iter().any(|h| name.contains(h))
}

pub(crate) fn any(windows: &[Window]) -> bool {
    windows.iter().any(|w| is_private(&w.app))
}

/// Blacks out what shows of the private windows. `windows` are front to back.
pub(crate) fn blank(picture: &mut RgbImage, display: &Display, windows: &[Window]) {
    if !any(windows) {
        return;
    }
    paint(picture, display, windows, false, |window| {
        let private = is_private(&window.app);
        (private || window.solid).then_some(private)
    });
}

/// Blacks out parts of a picture of `display`, painting back to front. `of` says what each window
/// does where it is: `Some(true)` hides, `Some(false)` shows, `None` leaves what is behind it.
/// `hidden` is what becomes of the parts no window covers.
pub(crate) fn paint(
    picture: &mut RgbImage,
    display: &Display,
    windows: &[Window],
    hidden: bool,
    of: impl Fn(&Window) -> Option<bool>,
) {
    let (width, height) = picture.dimensions();
    // A picture has more dots than the display has points on a sharp screen.
    let sx = f64::from(width) / f64::from(display.width.max(1));
    let sy = f64::from(height) / f64::from(display.height.max(1));
    let mut hide = vec![hidden; width as usize * height as usize];
    // Back to front, so a window in front uncovers, or covers, what is behind it.
    for window in windows.iter().rev() {
        let Some(private) = of(window) else {
            continue;
        };
        let span = |start: i32, size: u32, origin: i32, scale: f64, most: u32| {
            let from = f64::from(start.saturating_sub(origin)) * scale;
            let to = from + f64::from(size) * scale;
            // Rounded outwards when hiding and inwards when uncovering: no edge shows.
            let (from, to) = if private {
                (from.floor(), to.ceil())
            } else {
                (from.ceil(), to.floor())
            };
            (
                from.clamp(0.0, f64::from(most)) as u32,
                to.clamp(0.0, f64::from(most)) as u32,
            )
        };
        let (left, right) = span(window.x, window.width, display.x, sx, width);
        let (top, bottom) = span(window.y, window.height, display.y, sy, height);
        for y in top..bottom {
            for x in left..right {
                hide[y as usize * width as usize + x as usize] = private;
            }
        }
    }
    for (pixel, hidden) in picture.pixels_mut().zip(hide) {
        if hidden {
            *pixel = Rgb([0, 0, 0]);
        }
    }
}

pub(crate) fn kept_out(app: &str) -> Fail {
    (
        "private_app",
        format!(
            "HQ is kept out of {app}: it holds passwords or codes. Ask the owner to do that part, or to close its window."
        ),
    )
}

/// Refuses a click, scroll or drag that would land on a private window.
pub(crate) fn may_point(windows: &[Window], (x, y): (i32, i32)) -> Result<(), Fail> {
    let inside = |w: &&Window| {
        let (x, y) = (i64::from(x), i64::from(y));
        x >= i64::from(w.x)
            && y >= i64::from(w.y)
            && x < i64::from(w.x) + i64::from(w.width)
            && y < i64::from(w.y) + i64::from(w.height)
    };
    match windows
        .iter()
        .filter(|w| w.solid || is_private(&w.app))
        .find(inside)
    {
        Some(w) if is_private(&w.app) => Err(kept_out(&w.app)),
        _ => Ok(()),
    }
}

/// Refuses typing or reading while a private window has the keyboard, or is the one in front.
pub(crate) fn may_type(windows: &[Window]) -> Result<(), Fail> {
    let typable = |w: &&Window| is_private(&w.app) && w.width >= TYPABLE && w.height >= TYPABLE;
    let front = windows
        .iter()
        .find(|w| w.focused)
        .or_else(|| windows.iter().find(|w| w.solid || typable(w)));
    match front {
        Some(w) if is_private(&w.app) => Err(kept_out(&w.app)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(app: &str, x: i32, y: i32, width: u32, height: u32) -> Window {
        Window {
            app: app.into(),
            x,
            y,
            width,
            height,
            solid: true,
            ..Window::default()
        }
    }

    fn display() -> Display {
        Display {
            index: 0,
            x: 100,
            y: 0,
            width: 200,
            height: 100,
            main: true,
        }
    }

    /// A white picture of twice the display's size, as a sharp screen gives.
    fn after(windows: &[Window]) -> RgbImage {
        let mut picture = RgbImage::from_pixel(400, 200, Rgb([255, 255, 255]));
        blank(&mut picture, &display(), windows);
        picture
    }

    fn black(picture: &RgbImage, x: u32, y: u32) -> bool {
        picture.get_pixel(x, y).0 == [0, 0, 0]
    }

    #[test]
    fn password_and_code_apps_are_known_by_name() {
        for app in [
            "1Password",
            "1Password 7 - Password Manager",
            "Bitwarden",
            "KeePassXC",
            "Keychain Access",
            "Passwords",
            "Proton Pass",
            "org.gnome.World.Secrets",
            "Yubico Authenticator",
        ] {
            assert!(is_private(app), "{app}");
        }
        for app in ["Safari", "Terminal", "Password Reset - Notes", "xterm"] {
            assert!(!is_private(app), "{app}");
        }
    }

    #[test]
    fn a_private_window_is_blacked_out_where_it_shows_and_nowhere_else() {
        let vault = window("Bitwarden", 150, 20, 100, 60);
        let picture = after(std::slice::from_ref(&vault));
        assert!(black(&picture, 100, 40));
        assert!(black(&picture, 299, 159));
        assert!(!black(&picture, 99, 40));
        assert!(!black(&picture, 300, 160));

        // An editor in front hides the left half of it, so that half is the editor's picture.
        let editor = window("Editor", 100, 0, 100, 100);
        let picture = after(&[editor.clone(), vault.clone()]);
        assert!(!black(&picture, 100, 40));
        assert!(black(&picture, 250, 40));

        // A see-through overlay in front hides nothing.
        let overlay = Window {
            solid: false,
            ..window("Window Server", 100, 0, 200, 100)
        };
        assert!(black(&after(&[overlay, vault.clone()]), 100, 40));

        // Behind the editor entirely, nothing is touched.
        let wide = window("Editor", 100, 0, 200, 100);
        assert!(!black(&after(&[wide, vault]), 250, 40));
    }

    #[test]
    fn clicks_on_it_and_typing_into_it_are_refused() {
        let vault = window("1Password", 150, 20, 100, 60);
        let editor = window("Editor", 100, 0, 200, 100);
        let front = [vault.clone(), editor.clone()];
        let why = may_point(&front, (160, 30)).unwrap_err().1;
        assert!(why.contains("1Password"), "{why}");
        assert!(may_point(&front, (110, 10)).is_ok());
        assert!(may_type(&front).is_err());

        let behind = [editor.clone(), vault.clone()];
        assert!(may_point(&behind, (160, 30)).is_ok());
        assert!(may_type(&behind).is_ok());
        // Behind in the stack but holding the keyboard.
        let typing = Window {
            focused: true,
            ..vault.clone()
        };
        assert!(may_type(&[editor.clone(), typing]).is_err());

        // Its menu bar icon stops nobody typing, and a click on it is refused.
        let icon = Window {
            solid: false,
            ..window("1Password", 120, 0, 20, 10)
        };
        assert!(may_type(&[icon.clone(), editor.clone()]).is_ok());
        assert!(may_point(&[icon, editor], (125, 5)).is_err());
    }
}
