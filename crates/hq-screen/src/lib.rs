//! See and control the screen of the computer this runs on. The host answers these methods with
//! it, for the owner's Screen page and for HQ's own chat:
//!
//! - `screen.status`: which displays there are, what is missing to look or to act, and on a Mac
//!   whether it is `locked` and how long it has sat idle. The host adds its power, how soon it
//!   sleeps and who unlocked it.
//! - `screen.look`: one still picture of one display, as a JPEG. A caller that sends back the
//!   `etag` it already has gets `unchanged` and no picture, so a still screen costs nothing.
//! - `screen.ui`: what is on the display by name (buttons, links, fields, words), where the
//!   platform can say (macOS, Android), or the lines of text read off its picture (Linux with
//!   `tesseract`, `ocr`).
//! - `screen.app_look`, `screen.app_ui`, `screen.app_act`: the same three for one app's windows
//!   only (`only`).
//! - `screen.clipboard`: what was last copied there, for the owner to take to their own device.
//! - `screen.unlock`: types the password the owner stored on a Mac into its lock screen
//!   (`unlock`). `screen.unlock_set` and `screen.unlock_forget` are local only.
//! - `screen.act`: move, click, drag, scroll, type and press keys, or press and fill by name.
//!   Places are fractions of the picture (0 to 1), so a caller never has to know the screen's real
//!   size. A call not marked `owner` stops when the person moves the pointer (`takeover`).
//!
//! On a Windows PC whose HQ host runs in WSL2, the calls go to `hq-screen` on the Windows side
//! ([`serve_windows_link`]). Apart from that link, nothing here runs on its own, keeps a picture,
//! or listens. Each call opens the display, does
//! its one thing and lets go, and every key or button it presses it also releases, also when it
//! fails halfway. Who may call is the host's business (`hq-host`: the gate, lockdown).

mod action;
mod app;
mod elements;
mod link;
mod live;
mod ocr;
mod only;
mod permissions;
mod phone;
mod phone_memory;
mod phone_ui;
mod picture;
mod private;
mod run;
mod takeover;
#[cfg(any(target_os = "linux", test))]
mod tesseract;
mod unlock;

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
mod mac_ax;
#[cfg(target_os = "macos")]
mod mac_lock;
#[cfg(windows)]
mod win;
#[cfg(windows)]
mod win_ui;
#[cfg(target_os = "linux")]
mod x11;

#[cfg(test)]
mod tests;

pub use action::{Action, Button, Key, Modifier};
pub use app::{AppLink, call_app};
pub use elements::{Element, Named, plain_name};
use image::RgbImage;
pub use link::{Answer, LinkFile, ensure_link_file, read_link_file, run_helper};
pub use permissions::{permission_fix, permission_names};
pub use phone::{Adb, AdbProgram, Guard, call_phone, phones};
use serde::Serialize;
use serde_json::{Value, json};

/// Why a call failed: a stable code and a sentence for the person.
pub type Fail = (&'static str, String);

/// One display, in the units the pointer moves in (pixels on X11, points on macOS). A picture of
/// it may have more pixels than that (a Retina screen), which is why places are fractions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Display {
    pub index: usize,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub main: bool,
}

/// What a platform can do. One implementation per system, and a fake one in the tests.
pub(crate) trait Screen {
    fn platform(&self) -> &'static str;
    fn displays(&mut self) -> Result<Vec<Display>, Fail>;
    /// Permissions or parts that are missing: `screen_recording`, `accessibility`, `input`.
    fn missing(&mut self) -> Vec<&'static str>;
    fn capture(&mut self, display: &Display) -> Result<RgbImage, Fail>;
    /// A picture already made small and encoded, from a screen that does that itself.
    fn encoded(
        &mut self,
        _display: &Display,
        _max_width: u32,
        _quality: u8,
        _since: Option<&str>,
    ) -> Option<Result<picture::Picture, Fail>> {
        None
    }
    /// Moves the pointer, dragging when a button is held.
    fn pointer(&mut self, at: (i32, i32), held: Option<Button>) -> Result<(), Fail>;
    /// `count` is which click of a double or triple click this is.
    fn button(&mut self, at: (i32, i32), button: Button, down: bool, count: u8)
    -> Result<(), Fail>;
    /// Lines to scroll. Positive `dy` goes down the page, positive `dx` to the right.
    fn scroll(&mut self, at: (i32, i32), dx: i32, dy: i32) -> Result<(), Fail>;
    fn modifier(&mut self, modifier: Modifier, down: bool) -> Result<(), Fail>;
    fn key(&mut self, key: Key, down: bool) -> Result<(), Fail>;
    /// Types text that has no control characters in it.
    fn text(&mut self, text: &str) -> Result<(), Fail>;
    fn pause(&mut self, millis: u64) {
        std::thread::sleep(std::time::Duration::from_millis(millis));
    }
    /// Keeps the display on while somebody is looking at it.
    fn wake(&mut self) {}
    /// Whether there is no display only because it is switched off and looking will wake it.
    fn asleep(&mut self) -> bool {
        false
    }
    /// Why [`Screen::displays`] is empty, and what to do about it.
    fn no_display(&mut self) -> String {
        "HQ finds no display on this computer.".into()
    }
    /// The text last copied. Screens whose clipboard HQ cannot read say so.
    fn copied(&mut self) -> Result<String, Fail> {
        Err((
            "unsupported",
            "HQ cannot read what was copied on this kind of device".into(),
        ))
    }
    fn can_copy(&self) -> bool {
        false
    }
    /// The windows on the screen, front to back, for keeping HQ out of password apps
    /// ([`private`]). A screen that cannot say lists none.
    fn windows(&mut self) -> Result<Vec<private::Window>, Fail> {
        Ok(Vec::new())
    }
    /// A picture of that window alone, whatever is over it, where the screen can take one.
    fn capture_window(&mut self, _window: &private::Window) -> Option<Result<RgbImage, Fail>> {
        None
    }
    /// Brings `app` to the front: its `window`, or with none, by opening it.
    fn bring(&mut self, _app: &str, _window: Option<&private::Window>) -> Result<(), Fail> {
        Err((
            "unsupported",
            "HQ cannot bring an app to the front on this kind of screen".into(),
        ))
    }
    /// What that process has on screen by name, where the screen can ask it alone.
    fn app_elements(&mut self, _pid: u32) -> Option<Result<Vec<Element>, Fail>> {
        None
    }
    /// How long since anyone (or HQ) last moved the pointer or pressed a key, where the system
    /// says. The host works out from it how soon the computer will sleep.
    fn idle_secs(&mut self) -> Option<u64> {
        None
    }
    /// The lock of this computer, where HQ can open it with a stored password.
    fn lock(&mut self) -> Option<&'static dyn unlock::Lock> {
        None
    }
    /// Reads the words off a picture of this screen, where it cannot say what is on it by name:
    /// `tesseract`'s table and how much the picture was enlarged for it ([`ocr`]).
    fn read_picture(&mut self, _picture: &RgbImage) -> Option<Result<(String, u32), Fail>> {
        None
    }
    /// The app the last [`Screen::elements`] read, on a screen that reads one app at a time.
    fn front_app(&self) -> Option<&str> {
        None
    }
    /// What is on the display by name. Screens that cannot tell say so.
    fn elements(&mut self, _display: &Display) -> Result<Vec<Element>, Fail> {
        Err((
            "unsupported",
            "HQ cannot read this screen by name yet: look at the picture and use positions".into(),
        ))
    }
    /// Presses element `index` of the last [`Screen::elements`] the way an assistive program
    /// does. `false` when this screen has no such way, so its middle is clicked.
    fn press(&mut self, _index: usize, _element: &Element) -> Result<bool, Fail> {
        Ok(false)
    }
    /// Replaces what element `index` holds. `false` when this screen cannot, so it is typed over.
    fn fill(&mut self, _index: usize, _element: &Element, _text: &str) -> Result<bool, Fail> {
        Ok(false)
    }
    /// Where the pointer is, on a screen that has one.
    fn pointer_at(&mut self) -> Option<(i32, i32)> {
        None
    }
    /// What remembers where HQ left the pointer, on a screen a person may be sitting at.
    fn watch(&mut self) -> Option<&'static std::sync::Mutex<takeover::Watch>> {
        None
    }
    /// Asked before a look (`None`) and before each action: a screen may refuse either.
    fn may(&mut self, _action: Option<&Action>) -> Result<(), Fail> {
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn open() -> Result<x11::X11, Fail> {
    x11::X11::open()
}

#[cfg(target_os = "macos")]
fn open() -> Result<mac::Mac, Fail> {
    mac::Mac::open()
}

#[cfg(windows)]
fn open() -> Result<win::Win, Fail> {
    Ok(win::Win::default())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn open() -> Result<run::Unsupported, Fail> {
    Err((
        "unsupported",
        "HQ cannot see or control this kind of device's screen".into(),
    ))
}

/// One call at a time, so two callers never interleave their clicks and keys.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The turn a call takes. The owner's own look takes none: it only reads, and their tap must not
/// wait for a picture that is still on its way. HQ's looks take one, so nothing changes what is in
/// front between the check of which app that is and its picture.
fn turn(method: &str, params: &Value) -> Option<std::sync::MutexGuard<'static, ()>> {
    let owners_look =
        method == "screen.look" && params.get("owner").and_then(Value::as_bool) == Some(true);
    (!owners_look).then(|| TURN.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Keeps a computer that can be unlocked from afar reachable. The host calls it as it starts.
pub fn hold_reachable() {
    #[cfg(target_os = "macos")]
    mac_lock::hold_reachable();
}

/// The Windows side of this PC, once the host in WSL2 listens for it.
#[cfg(target_os = "linux")]
static WINDOWS: std::sync::OnceLock<std::sync::Arc<link::Hub>> = std::sync::OnceLock::new();

#[cfg(target_os = "linux")]
fn in_wsl() -> bool {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .is_ok_and(|release| release.to_ascii_lowercase().contains("microsoft"))
}

/// In WSL2, listens for the program on the Windows side once the owner has set the link up
/// (`key_file` exists). Anywhere else it does nothing. The host calls it as it starts.
pub fn serve_windows_link(key_file: std::path::PathBuf) {
    #[cfg(target_os = "linux")]
    if in_wsl() {
        std::thread::spawn(move || {
            loop {
                let port = link::read_link_file(&key_file).map(|f| f.port);
                let listener = port.and_then(|p| {
                    std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, p)).ok()
                });
                if let Some(listener) = listener {
                    let _ = WINDOWS.set(link::Hub::start(key_file, listener));
                    return;
                }
                std::thread::sleep(std::time::Duration::from_secs(5));
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = key_file;
}

/// Answers a `screen.*` method.
pub fn call(method: &str, params: &Value) -> Result<Value, Fail> {
    #[cfg(target_os = "linux")]
    if let Some(windows) = WINDOWS.get().filter(|w| w.enabled()) {
        return windows.ask(method, params);
    }
    live::waiting(method, params, || call_once(method, params))
}

fn call_once(method: &str, params: &Value) -> Result<Value, Fail> {
    let _turn = turn(method, params);
    match open() {
        Ok(mut screen) => run::call(&mut screen, method, params),
        Err((code, message)) if method == "screen.status" => Ok(json!({
            "supported": false,
            "can_look": false,
            "can_act": false,
            "displays": [],
            "missing": [code],
            "note": message,
        })),
        Err(fail) => Err(fail),
    }
}
