//! macOS: `screencapture` for pictures, Quartz events for the pointer and keys. The person allows
//! both once in System Settings, Privacy and Security: Screen Recording and Accessibility.

use std::process::{Command, Stdio};
use std::sync::Once;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use image::RgbImage;
use objc2_core_foundation::{
    CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint, CGRect,
};
use objc2_core_graphics::{
    CGDirectDisplayID, CGDisplayBounds, CGError, CGEvent, CGEventField, CGEventFlags,
    CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventType, CGGetActiveDisplayList,
    CGGetOnlineDisplayList, CGMainDisplayID, CGMouseButton, CGPreflightPostEventAccess,
    CGPreflightScreenCaptureAccess, CGRectMakeWithDictionaryRepresentation,
    CGRequestPostEventAccess, CGRequestScreenCaptureAccess, CGScrollEventUnit,
    CGSessionCopyCurrentDictionary, CGWindowListCopyWindowInfo, CGWindowListOption,
    kCGNullWindowID, kCGWindowAlpha, kCGWindowBounds, kCGWindowLayer, kCGWindowNumber,
    kCGWindowOwnerName, kCGWindowOwnerPID,
};

use crate::{Button, Display, Element, Fail, Key, Modifier, Screen, mac_ax, private};

const MAX_DISPLAYS: usize = 16;
const CAPTURE_LIMIT: Duration = Duration::from_secs(10);
/// How long one `caffeinate` keeps the display on, and how often a new one is started.
const AWAKE_SECS: u64 = 30;

pub(crate) struct Mac {
    source: Option<CFRetained<CGEventSource>>,
    flags: CGEventFlags,
    /// The elements of the last read, to press by, and the app they were read from.
    handles: Vec<mac_ax::Handle>,
    read_from: Option<String>,
}

/// Puts hq in the list in System Settings. Once per run, since a page that polls the status would
/// otherwise bring the dialog back each time.
fn ask_for_screen_recording() {
    static ASKED: Once = Once::new();
    ASKED.call_once(|| {
        CGRequestScreenCaptureAccess();
    });
}

fn failed(what: &str) -> Fail {
    ("screen_failed", format!("macOS would not {what}"))
}

impl Mac {
    pub(crate) fn open() -> Result<Self, Fail> {
        Ok(Self {
            source: CGEventSource::new(CGEventSourceStateID::HIDSystemState),
            flags: CGEventFlags::empty(),
            handles: Vec::new(),
            read_from: None,
        })
    }

    fn post(&self, event: Option<CFRetained<CGEvent>>) -> Result<(), Fail> {
        let event = event.ok_or_else(|| failed("make that input"))?;
        CGEvent::set_flags(Some(&event), self.flags);
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
        Ok(())
    }

    fn mouse(
        &self,
        kind: CGEventType,
        at: (i32, i32),
        button: CGMouseButton,
        click: Option<u8>,
    ) -> Result<(), Fail> {
        let point = CGPoint {
            x: f64::from(at.0),
            y: f64::from(at.1),
        };
        let event = CGEvent::new_mouse_event(self.source.as_deref(), kind, point, button);
        if let (Some(event), Some(count)) = (event.as_deref(), click) {
            CGEvent::set_integer_value_field(
                Some(event),
                CGEventField::MouseEventClickState,
                i64::from(count),
            );
        }
        self.post(event)
    }

    fn keycode(&self, code: u16, down: bool) -> Result<(), Fail> {
        self.post(CGEvent::new_keyboard_event(
            self.source.as_deref(),
            code,
            down,
        ))
    }

    fn unicode(&self, text: &str, down: bool) -> Result<(), Fail> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let event = CGEvent::new_keyboard_event(self.source.as_deref(), 0, down);
        if let Some(event) = event.as_deref() {
            // SAFETY: `units` outlives the call and its length is passed with it; the event
            // copies the string.
            unsafe {
                CGEvent::keyboard_set_unicode_string(Some(event), units.len() as _, units.as_ptr());
            }
        }
        self.post(event)
    }
}

fn bounds(id: CGDirectDisplayID, index: usize, main: CGDirectDisplayID) -> Display {
    let rect = CGDisplayBounds(id);
    Display {
        index,
        x: rect.origin.x as i32,
        y: rect.origin.y as i32,
        width: rect.size.width.max(0.0) as u32,
        height: rect.size.height.max(0.0) as u32,
        main: id == main,
    }
}

/// One JPEG from `screencapture`, of what `what` says.
fn screencapture(what: &[&str]) -> Result<Vec<u8>, Fail> {
    // Private to this user, and gone when this returns.
    let dir = tempfile::tempdir().map_err(|e| no_picture(e.to_string()))?;
    let file = dir.path().join("screen.jpg");
    let mut child = Command::new("/usr/sbin/screencapture")
        .args(["-x", "-t", "jpg"])
        .args(what)
        .arg(&file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| no_picture(e.to_string()))?;
    let started = Instant::now();
    loop {
        match child.try_wait().map_err(|e| no_picture(e.to_string()))? {
            Some(status) if status.success() => break,
            Some(status) => return Err(no_picture(format!("screencapture ended with {status}"))),
            None if started.elapsed() > CAPTURE_LIMIT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(no_picture("it took too long".into()));
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    std::fs::read(&file).map_err(|e| no_picture(e.to_string()))
}

fn no_picture(why: String) -> Fail {
    (
        "capture_failed",
        format!("could not take the picture: {why}"),
    )
}

/// One entry of the system's window list. Bounds are in the same points as the displays.
fn window(entry: &CFDictionary<CFString, CFType>) -> Option<private::Window> {
    // SAFETY: these are constant strings of CoreGraphics, set before the process starts.
    let (owner, bounds, layer, alpha, id, pid) = unsafe {
        (
            kCGWindowOwnerName,
            kCGWindowBounds,
            kCGWindowLayer,
            kCGWindowAlpha,
            kCGWindowNumber,
            kCGWindowOwnerPID,
        )
    };
    let number = |key: &CFString| {
        entry
            .get(key)
            .and_then(|v| v.downcast_ref::<CFNumber>().and_then(CFNumber::as_f64))
    };
    let at = entry.get(bounds)?;
    let mut rect = CGRect::default();
    // SAFETY: the dictionary is the one the list gives for a window's bounds, and `rect` is a
    // place for one rectangle.
    let read = unsafe {
        CGRectMakeWithDictionaryRepresentation(at.downcast_ref::<CFDictionary>(), &mut rect)
    };
    if !read {
        return None;
    }
    let solid = number(layer) == Some(0.0) && number(alpha).is_some_and(|a| a >= 0.99);
    Some(private::Window {
        app: entry
            .get(owner)
            .and_then(|v| v.downcast_ref::<CFString>().map(|s| s.to_string()))
            .unwrap_or_default(),
        x: rect.origin.x.floor() as i32,
        y: rect.origin.y.floor() as i32,
        width: rect.size.width.ceil().max(0.0) as u32,
        height: rect.size.height.ceil().max(0.0) as u32,
        solid,
        focused: false,
        // The Dock and the menu bar list windows far bigger than what they draw, so only
        // ordinary windows count. A picture of one app is taken window by window anyway.
        covers: solid,
        id: number(id).map_or(0, |n| n as u64),
        pid: number(pid).map_or(0, |n| n as u32),
    })
}

/// The system's list of windows on the screen, front to back.
fn window_list() -> Option<CFRetained<CFArray<CFDictionary<CFString, CFType>>>> {
    let list = CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        kCGNullWindowID,
    )?;
    // SAFETY: the window list holds dictionaries with CFString keys and CF values.
    Some(unsafe { CFRetained::cast_unchecked(list) })
}

/// The process that owns the front app window, for when the system will not say which app is in
/// front. Small windows are left out: an ordinary layer also holds indicators and badges.
fn front_window_owner() -> Option<i32> {
    // SAFETY: a constant string of CoreGraphics, set before the process starts.
    let pid = unsafe { kCGWindowOwnerPID };
    let list = window_list()?;
    (0..list.len())
        .filter_map(|i| list.get(i))
        .find_map(|entry| {
            let shown = window(&entry)?;
            if !shown.solid || shown.width < 100 || shown.height < 100 {
                return None;
            }
            let number = entry.get(pid)?.downcast_ref::<CFNumber>()?.as_i64()?;
            i32::try_from(number).ok()
        })
}

fn no_accessibility_to_read() -> Fail {
    (
        "accessibility_permission",
        "HQ is not allowed to read this screen by name yet. On the Mac: System Settings, \
         Privacy and Security, Accessibility, then turn on hq and restart the HQ host."
            .into(),
    )
}

/// Virtual key codes of the US (ANSI) layout, for shortcuts such as Command V.
fn char_code(c: char) -> Option<u16> {
    const CODES: &[(char, u16)] = &[
        ('a', 0),
        ('s', 1),
        ('d', 2),
        ('f', 3),
        ('h', 4),
        ('g', 5),
        ('z', 6),
        ('x', 7),
        ('c', 8),
        ('v', 9),
        ('b', 11),
        ('q', 12),
        ('w', 13),
        ('e', 14),
        ('r', 15),
        ('y', 16),
        ('t', 17),
        ('1', 18),
        ('2', 19),
        ('3', 20),
        ('4', 21),
        ('6', 22),
        ('5', 23),
        ('=', 24),
        ('9', 25),
        ('7', 26),
        ('-', 27),
        ('8', 28),
        ('0', 29),
        (']', 30),
        ('o', 31),
        ('u', 32),
        ('[', 33),
        ('i', 34),
        ('p', 35),
        ('l', 37),
        ('j', 38),
        ('\'', 39),
        ('k', 40),
        (';', 41),
        ('\\', 42),
        (',', 43),
        ('/', 44),
        ('n', 45),
        ('m', 46),
        ('.', 47),
        ('`', 50),
    ];
    CODES.iter().find(|(k, _)| *k == c).map(|(_, code)| *code)
}

fn key_code(key: Key) -> Option<u16> {
    Some(match key {
        Key::Return => 36,
        Key::Tab => 48,
        Key::Space => 49,
        Key::Backspace => 51,
        Key::Escape => 53,
        Key::Delete => 117,
        Key::Home => 115,
        Key::End => 119,
        Key::PageUp => 116,
        Key::PageDown => 121,
        Key::Left => 123,
        Key::Right => 124,
        Key::Down => 125,
        Key::Up => 126,
        Key::Function(n) => *[122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111]
            .get(usize::from(n).checked_sub(1)?)?,
        Key::Char(c) => return char_code(c),
        // A phone's keys, refused before they get here.
        Key::Back | Key::HomeScreen | Key::Recents | Key::Wake => return None,
    })
}

fn mouse_parts(button: Button) -> (CGMouseButton, [CGEventType; 3]) {
    match button {
        Button::Left => (
            CGMouseButton::Left,
            [
                CGEventType::LeftMouseDown,
                CGEventType::LeftMouseUp,
                CGEventType::LeftMouseDragged,
            ],
        ),
        Button::Right => (
            CGMouseButton::Right,
            [
                CGEventType::RightMouseDown,
                CGEventType::RightMouseUp,
                CGEventType::RightMouseDragged,
            ],
        ),
        Button::Middle => (
            CGMouseButton::Center,
            [
                CGEventType::OtherMouseDown,
                CGEventType::OtherMouseUp,
                CGEventType::OtherMouseDragged,
            ],
        ),
    }
}

impl Screen for Mac {
    fn platform(&self) -> &'static str {
        "macos"
    }

    fn displays(&mut self) -> Result<Vec<Display>, Fail> {
        let mut ids = [0 as CGDirectDisplayID; MAX_DISPLAYS];
        let mut count = 0u32;
        // SAFETY: the list has room for MAX_DISPLAYS entries, which is the limit passed.
        let result =
            unsafe { CGGetActiveDisplayList(MAX_DISPLAYS as u32, ids.as_mut_ptr(), &mut count) };
        if result != CGError::Success {
            return Err(failed("list the displays"));
        }
        let main = CGMainDisplayID();
        Ok(ids[..(count as usize).min(MAX_DISPLAYS)]
            .iter()
            .enumerate()
            .map(|(index, id)| bounds(*id, index, main))
            .collect())
    }

    fn asleep(&mut self) -> bool {
        if CGSessionCopyCurrentDictionary().is_none() {
            return false;
        }
        let mut ids = [0 as CGDirectDisplayID; MAX_DISPLAYS];
        let mut online = 0u32;
        // SAFETY: the list has room for MAX_DISPLAYS entries, which is the limit passed.
        let listed =
            unsafe { CGGetOnlineDisplayList(MAX_DISPLAYS as u32, ids.as_mut_ptr(), &mut online) };
        listed == CGError::Success && online > 0
    }

    fn no_display(&mut self) -> String {
        // No session dictionary: the process was started outside the desktop, over SSH say.
        if CGSessionCopyCurrentDictionary().is_none() {
            return "HQ on this Mac is not running in the signed-in desktop session, so it has no \
                    screen. On that Mac, signed in, open Terminal and run `hq host install`."
                .into();
        }
        if self.asleep() {
            "The Mac's display is asleep and did not wake in time. Try again in a few seconds."
                .into()
        } else {
            "macOS reports no display on this Mac: its lid may be closed with no other screen \
             connected."
                .into()
        }
    }

    fn missing(&mut self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        if !CGPreflightScreenCaptureAccess() {
            ask_for_screen_recording();
            missing.push("screen_recording");
        }
        if !CGPreflightPostEventAccess() {
            // Puts hq in the list in System Settings, so the person only has to switch it on.
            CGRequestPostEventAccess();
            missing.push("accessibility");
        }
        missing
    }

    fn windows(&mut self) -> Result<Vec<private::Window>, Fail> {
        // Front to back. Owner names need no permission beyond the one for pictures.
        let list = window_list().ok_or_else(|| failed("list the windows"))?;
        Ok((0..list.len())
            .filter_map(|i| list.get(i))
            .filter_map(|entry| window(&entry))
            .collect())
    }

    fn capture(&mut self, display: &Display) -> Result<RgbImage, Fail> {
        if !CGPreflightScreenCaptureAccess() {
            ask_for_screen_recording();
            return Err((
                "screen_recording_permission",
                "HQ is not allowed to see this screen yet. On the Mac: System Settings, Privacy \
                 and Security, Screen Recording, then turn on hq and restart the HQ host."
                    .into(),
            ));
        }
        let area = format!(
            "{},{},{},{}",
            display.x, display.y, display.width, display.height
        );
        let jpeg = screencapture(&["-C", "-R", &area])?;
        crate::picture::read_capture(&jpeg).map_err(|e| no_picture(e.to_string()))
    }

    fn capture_window(&mut self, window: &private::Window) -> Option<Result<RgbImage, Fail>> {
        // `-o` leaves out the shadow, so the picture is exactly the window's size.
        // Not through the kept last picture: that one is for the screen itself.
        Some(
            screencapture(&["-o", "-l", &window.id.to_string()]).and_then(|jpeg| {
                image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg)
                    .map(|picture| picture.into_rgb8())
                    .map_err(|e| no_picture(e.to_string()))
            }),
        )
    }

    fn bring(&mut self, app: &str, window: Option<&private::Window>) -> Result<(), Fail> {
        if let Some(window) = window {
            return match mac_ax::bring(window.pid) {
                true => Ok(()),
                false => Err(failed("bring that app to the front")),
            };
        }
        // The name is checked before it gets here (`only.rs`): it cannot be a path or a flag.
        let opened = Command::new("/usr/bin/open")
            .args(["-a", app])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        match opened {
            true => Ok(()),
            false => Err(failed("open that app")),
        }
    }

    fn app_elements(&mut self, pid: u32) -> Option<Result<Vec<Element>, Fail>> {
        if !CGPreflightPostEventAccess() {
            return Some(Err(no_accessibility_to_read()));
        }
        Some(mac_ax::read_app(pid).map(|found| {
            let (elements, handles) = found.into_iter().unzip();
            self.handles = handles;
            elements
        }))
    }

    fn elements(&mut self, _: &Display) -> Result<Vec<Element>, Fail> {
        if !CGPreflightPostEventAccess() {
            return Err(no_accessibility_to_read());
        }
        let read = mac_ax::read(front_window_owner()).map_err(|why| match why {
            mac_ax::Unread::NotAllowed => no_accessibility_to_read(),
            mac_ax::Unread::NoFrontApp(code) => {
                use crate::unlock::Lock;
                let why = match crate::mac_lock::MacLock.locked() {
                    Some(true) => {
                        "This Mac is locked, so nothing on it can be read by name.".to_string()
                    }
                    _ => format!(
                        "macOS did not say which app is in front (accessibility error {code}): \
                         look at the picture instead"
                    ),
                };
                ("screen_failed", why)
            }
        })?;
        let (elements, handles) = read.elements.into_iter().unzip();
        self.handles = handles;
        self.read_from = read.app;
        Ok(elements)
    }

    fn front_app(&self) -> Option<&str> {
        self.read_from.as_deref()
    }

    fn press(&mut self, index: usize, _: &Element) -> Result<bool, Fail> {
        Ok(self.handles.get(index).is_some_and(|h| mac_ax::press(h)))
    }

    fn pointer_at(&mut self) -> Option<(i32, i32)> {
        let event = CGEvent::new(None)?;
        let at = CGEvent::location(Some(&event));
        Some((at.x.round() as i32, at.y.round() as i32))
    }

    fn watch(&mut self) -> Option<&'static std::sync::Mutex<crate::takeover::Watch>> {
        Some(&crate::takeover::COMPUTER)
    }

    fn pointer(&mut self, at: (i32, i32), held: Option<Button>) -> Result<(), Fail> {
        match held {
            Some(button) => {
                let (code, [_, _, dragged]) = mouse_parts(button);
                self.mouse(dragged, at, code, None)
            }
            None => self.mouse(CGEventType::MouseMoved, at, CGMouseButton::Left, None),
        }
    }

    fn button(
        &mut self,
        at: (i32, i32),
        button: Button,
        down: bool,
        count: u8,
    ) -> Result<(), Fail> {
        let (code, [press, release, _]) = mouse_parts(button);
        self.mouse(if down { press } else { release }, at, code, Some(count))
    }

    fn scroll(&mut self, _at: (i32, i32), dx: i32, dy: i32) -> Result<(), Fail> {
        // Quartz counts up and left as positive.
        self.post(CGEvent::new_scroll_wheel_event2(
            self.source.as_deref(),
            CGScrollEventUnit::Line,
            2,
            -dy,
            -dx,
            0,
        ))
    }

    fn modifier(&mut self, modifier: Modifier, down: bool) -> Result<(), Fail> {
        let (code, flag) = match modifier {
            Modifier::Cmd => (55, CGEventFlags::MaskCommand),
            Modifier::Shift => (56, CGEventFlags::MaskShift),
            Modifier::Alt => (58, CGEventFlags::MaskAlternate),
            Modifier::Ctrl => (59, CGEventFlags::MaskControl),
        };
        self.flags.set(flag, down);
        self.keycode(code, down)
    }

    fn key(&mut self, key: Key, down: bool) -> Result<(), Fail> {
        match (key_code(key), key) {
            (Some(code), _) => self.keycode(code, down),
            (None, Key::Char(c)) => self.unicode(&c.to_string(), down),
            (None, _) => Err(failed("press that key")),
        }
    }

    fn text(&mut self, text: &str) -> Result<(), Fail> {
        // One event carries at most 20 UTF-16 units, and never half a character.
        let mut chunk = String::new();
        let mut units = 0;
        let mut chunks = Vec::new();
        for c in text.chars() {
            if units + c.len_utf16() > 20 {
                chunks.push(std::mem::take(&mut chunk));
                units = 0;
            }
            units += c.len_utf16();
            chunk.push(c);
        }
        chunks.push(chunk);
        for chunk in chunks.iter().filter(|c| !c.is_empty()) {
            self.unicode(chunk, true)?;
            self.unicode(chunk, false)?;
            self.pause(10);
        }
        Ok(())
    }

    fn can_copy(&self) -> bool {
        true
    }

    fn copied(&mut self) -> Result<String, Fail> {
        // Without a locale, `pbpaste` garbles anything that is not plain English.
        let out = Command::new("/usr/bin/pbpaste")
            .env("LC_CTYPE", "UTF-8")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|_| failed("read what was copied"))?;
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn idle_secs(&mut self) -> Option<u64> {
        // `kCGAnyInputEventType`: any key, button or movement.
        let secs = CGEventSource::seconds_since_last_event_type(
            CGEventSourceStateID::CombinedSessionState,
            CGEventType(u32::MAX),
        );
        (secs.is_finite() && secs >= 0.0).then_some(secs as u64)
    }

    fn lock(&mut self) -> Option<&'static dyn crate::unlock::Lock> {
        Some(&crate::mac_lock::MacLock)
    }

    fn wake(&mut self) {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if now.saturating_sub(LAST.load(Ordering::Relaxed)) < AWAKE_SECS * 2 / 3 {
            return;
        }
        LAST.store(now, Ordering::Relaxed);
        // `-u` says a person is active, which also turns a sleeping display back on.
        let child = Command::new("/usr/bin/caffeinate")
            .args(["-u", "-t", &AWAKE_SECS.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
}
