//! An Android phone this computer reaches with `adb`, as one more screen: `screencap` to look and
//! `input` to tap, swipe and type. Nothing is installed on the phone. What lets the computer in is
//! "Allow USB debugging", accepted once on the phone.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use image::RgbImage;
use serde_json::{Value, json};

use crate::action::{Action, Button, Key, Modifier};
use crate::phone_memory::{self, Way};
use crate::{Display, Element, Fail, Screen, live, phone_ui, run};

/// How `adb` is run. The real one is [`AdbProgram`]; tests put a fake in its place.
pub trait Adb {
    /// Runs `adb <args>` and returns what it printed, as bytes.
    fn run(&self, args: &[&str]) -> Result<Vec<u8>, Fail>;
}

/// What keeps HQ out of some apps: given the phone's own lines about what is in front, `Err` with a
/// sentence when HQ may neither see nor touch it.
pub type Guard<'a> = &'a dyn Fn(&str) -> Result<(), String>;

/// Longest one `adb` call runs.
const ADB_LIMIT: Duration = Duration::from_secs(30);
/// Output kept from one call: more than any phone's screenshot.
const MAX_OUTPUT: usize = 32 * 1024 * 1024;
/// What `adb` needs of the host's environment. The rest stays here.
const PASS_ENV: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "PATH",
    "TMPDIR",
    "XDG_RUNTIME_DIR",
    "ANDROID_HOME",
    "ANDROID_SDK_ROOT",
    "ANDROID_USER_HOME",
    "ANDROID_ADB_SERVER_PORT",
];
/// A finger that moved less than this many pixels has tapped.
const STILL: i32 = 12;
/// A press this long is a long press, and starts a drag.
const LONG_PRESS_MS: u32 = 700;
/// How long a tapped field gets to bring up the keyboard.
const KEYBOARD_MILLIS: u64 = 400;
/// Most characters deleted from a field before it is typed into again.
const MAX_CLEARED: usize = 500;
/// Deleted from a password field, which does not say how much it holds.
const UNKNOWN_HELD: usize = 64;
/// Wakes the screen at the head of the next command, so waking is not a trip of its own.
const WAKE: &str = "input keyevent 224 >/dev/null 2>&1; ";
/// How long a dark screen gets to light before it is pictured again.
const LIGHTS_MILLIS: u64 = 400;

/// The `adb` program on this computer.
pub struct AdbProgram(pub PathBuf);

/// Reads a pipe on its own thread. `adb` may leave a server running that still holds the pipe, so
/// nothing here waits for the pipe to close.
fn drain(mut pipe: impl Read + Send + 'static) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut chunk = vec![0u8; 64 * 1024];
        let mut kept = 0usize;
        while let Ok(n) = pipe.read(&mut chunk) {
            if n == 0 || kept >= MAX_OUTPUT || tx.send(chunk[..n].to_vec()).is_err() {
                break;
            }
            kept += n;
        }
    });
    rx
}

fn collect(rx: &mpsc::Receiver<Vec<u8>>, out: &mut Vec<u8>, wait: Duration) {
    while let Ok(chunk) = rx.recv_timeout(wait) {
        out.extend_from_slice(&chunk);
    }
}

/// Why `adb` failed, in our own words: nothing the phone printed is passed on.
fn said(stderr: &str) -> Fail {
    let text = stderr.to_ascii_lowercase();
    if text.contains("unauthorized") {
        (
            "phone_unauthorized",
            "that phone has not allowed this computer yet: unlock it and tap Allow on \"Allow USB debugging\"".into(),
        )
    } else if text.contains("offline")
        || text.contains("no devices")
        || (text.contains("device '") && text.contains("not found"))
    {
        (
            "phone_gone",
            "that phone is not connected to the computer any more".into(),
        )
    } else {
        ("screen_failed", "adb could not do that on the phone".into())
    }
}

impl Adb for AdbProgram {
    fn run(&self, args: &[&str]) -> Result<Vec<u8>, Fail> {
        let mut command = Command::new(&self.0);
        command
            .args(args)
            .env_clear()
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in PASS_ENV {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        let failed = |e: std::io::Error| ("screen_failed", format!("adb could not be run: {e}"));
        let mut child = command.spawn().map_err(failed)?;
        let out_rx = child.stdout.take().map(drain);
        let err_rx = child.stderr.take().map(drain);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let started = Instant::now();
        let status = loop {
            if let Some(rx) = &out_rx {
                collect(rx, &mut out, Duration::ZERO);
            }
            if let Some(status) = child.try_wait().map_err(failed)? {
                break status;
            }
            if started.elapsed() > ADB_LIMIT {
                let _ = child.kill();
                let _ = child.wait();
                return Err(("screen_failed", "the phone did not answer in time".into()));
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        if let Some(rx) = &out_rx {
            collect(rx, &mut out, Duration::from_millis(500));
        }
        if let Some(rx) = &err_rx {
            collect(rx, &mut err, Duration::from_millis(100));
        }
        if !status.success() {
            return Err(said(&String::from_utf8_lossy(&err)));
        }
        Ok(out)
    }
}

/// The phones `adb` lists here, each with its serial, model and state.
pub fn phones(adb: &dyn Adb) -> Vec<Value> {
    let Ok(out) = adb.run(&["devices", "-l"]) else {
        return Vec::new();
    };
    let plain = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && !s.starts_with('-')
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '_' | '-'))
    };
    String::from_utf8_lossy(&out)
        .lines()
        .filter(|l| !l.starts_with("List of devices") && !l.starts_with('*'))
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let serial = words.next().filter(|s| plain(s))?;
            let state = match words.next()? {
                "device" => "ready",
                "unauthorized" => "unauthorized",
                _ => "offline",
            };
            let model = words
                .find_map(|w| w.strip_prefix("model:"))
                .filter(|m| plain(m))
                .map_or_else(|| serial.to_string(), |m| m.replace('_', " "));
            Some(json!({ "serial": serial, "model": model, "state": state }))
        })
        .collect()
}

/// Answers `screen.phone_look`, `screen.phone_ui` and `screen.phone_act` for one phone. The caller has checked that
/// `serial` is a plain serial. With a `guard`, some apps are kept out of reach.
pub fn call_phone(
    adb: &dyn Adb,
    serial: &str,
    method: &str,
    params: &Value,
    guard: Option<Guard<'_>>,
) -> Result<Value, Fail> {
    let method = match method {
        "screen.phone_ui" => "screen.ui",
        "screen.phone_look" => "screen.look",
        "screen.phone_act" => "screen.act",
        other => return Err(("unknown_method", format!("no method {other:?}"))),
    };
    // Woken once a request. A wait that woke it again and again would light a phone that was
    // locked while the wait was running.
    let mut woken = false;
    live::waiting(method, params, || {
        let _turn = crate::turn(method, params);
        let mut phone = Phone::new(adb, serial, guard);
        phone.woken = std::mem::replace(&mut woken, true);
        run::call(&mut phone, method, params)
    })
}

/// What a finger does, in screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gesture {
    Tap((i32, i32)),
    Hold((i32, i32), u32),
    Drag((i32, i32), (i32, i32), u32),
    Swipe((i32, i32), (i32, i32), u32),
}

/// A button going down or up, read as a finger: the gesture is known when it lifts.
pub(crate) fn finger(
    press: &mut Option<((i32, i32), Button)>,
    at: (i32, i32),
    button: Button,
    down: bool,
) -> Result<Option<Gesture>, Fail> {
    if button == Button::Middle {
        return Err(("invalid", "a phone has no middle button".into()));
    }
    if down {
        *press = Some((at, button));
        return Ok(None);
    }
    let Some((from, button)) = press.take() else {
        return Ok(None);
    };
    Ok(Some(
        if (at.0 - from.0).abs() > STILL || (at.1 - from.1).abs() > STILL {
            Gesture::Drag(from, at, LONG_PRESS_MS)
        } else if button == Button::Right {
            Gesture::Hold(from, LONG_PRESS_MS)
        } else {
            Gesture::Tap(from)
        },
    ))
}

/// A scroll of `dx` and `dy` lines as a swipe. `None` when there is nowhere to go.
pub(crate) fn scrolled(
    at: (i32, i32),
    dx: i32,
    dy: i32,
    (width, height): (u32, u32),
) -> Option<Gesture> {
    // One line is a thirtieth of the screen. Going down the page drags the finger up.
    let line = (height / 30) as i32;
    let keep = |v: i32, size: u32| v.clamp(1, (size as i32 - 2).max(1));
    let to = (
        keep(at.0.saturating_sub(dx.saturating_mul(line)), width),
        keep(at.1.saturating_sub(dy.saturating_mul(line)), height),
    );
    (to != at).then_some(Gesture::Swipe(at, to, 300))
}

pub(crate) struct Phone<'a> {
    adb: &'a dyn Adb,
    serial: &'a str,
    guard: Option<Guard<'a>>,
    size: Option<(u32, u32)>,
    /// A finger that is down: where it went down, and with which button.
    press: Option<((i32, i32), Button)>,
    mods: Vec<Modifier>,
    /// This request already woke the display.
    woken: bool,
    /// The wake that goes with the next command.
    wake_due: bool,
}

/// `text` as one word of the phone's shell.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// `input text` turns `%s` into a space, so a real `%s` is typed in two halves.
fn halves(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut from = 0;
    for (at, _) in text.match_indices("%s") {
        out.push(&text[from..=at]);
        from = at + 1;
    }
    out.push(&text[from..]);
    out
}

/// `WxH`, as in `cur=1080x2400`.
fn size_of(word: &str) -> Option<(u32, u32)> {
    let (w, h) = word.split_once('x')?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    ((1..=16_384).contains(&w) && (1..=16_384).contains(&h)).then_some((w, h))
}

impl<'a> Phone<'a> {
    pub(crate) fn new(adb: &'a dyn Adb, serial: &'a str, guard: Option<Guard<'a>>) -> Self {
        Self {
            adb,
            serial,
            guard,
            size: None,
            press: None,
            mods: Vec::new(),
            woken: false,
            wake_due: false,
        }
    }

    /// Runs `command` on the phone, with the wake in front of it when one is due.
    fn run(&mut self, verb: &str, command: &str) -> Result<Vec<u8>, Fail> {
        let wake = if std::mem::take(&mut self.wake_due) {
            WAKE
        } else {
            ""
        };
        let command = format!("{wake}{command}");
        self.adb.run(&["-s", self.serial, verb, &command])
    }

    fn shell(&mut self, command: &str) -> Result<String, Fail> {
        let out = self.run("shell", command)?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    fn png(&mut self) -> Result<RgbImage, Fail> {
        let png = self.run("exec-out", "screencap -p")?;
        image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .map(|i| i.to_rgb8())
            .map_err(|_| ("capture_failed", "the phone sent no picture".into()))
    }

    /// The picture, taken the way that has been quicker on this phone.
    fn pictured(&mut self) -> Result<RgbImage, Fail> {
        let way = phone_memory::way(self.serial);
        let started = Instant::now();
        let image = match way {
            Way::Png => self.png()?,
            Way::Packed => {
                let packed = self.run("exec-out", "screencap 2>/dev/null | gzip -1")?;
                match phone_memory::unpacked(&packed) {
                    Some(image) => image,
                    None => {
                        // Only a phone that then gives a PNG is one that cannot do this.
                        let image = self.png()?;
                        phone_memory::png_only(self.serial);
                        return Ok(image);
                    }
                }
            }
        };
        phone_memory::took(self.serial, way, started.elapsed());
        Ok(image)
    }

    /// The screen as it is turned now, which is what `input` and `screencap` both use.
    fn size(&mut self) -> Result<(u32, u32), Fail> {
        if let Some(size) = self.size.or_else(|| phone_memory::size(self.serial)) {
            self.size = Some(size);
            return Ok(size);
        }
        let windows = self.shell("dumpsys window displays")?;
        let turned = windows
            .split_whitespace()
            .find_map(|w| w.strip_prefix("cur=").and_then(size_of));
        let size = match turned {
            Some(size) => size,
            // `Physical size: 1080x2400`, then `Override size:` when one is set, which wins.
            None => self
                .shell("wm size")?
                .split_whitespace()
                .filter_map(size_of)
                .next_back()
                .ok_or((
                    "display",
                    "the phone did not say how big its screen is".to_string(),
                ))?,
        };
        self.size = Some(size);
        phone_memory::keep_size(self.serial, size);
        Ok(size)
    }

    fn gesture(&mut self, gesture: Gesture) -> Result<(), Fail> {
        let command = match gesture {
            Gesture::Tap((x, y)) => format!("input tap {x} {y}"),
            // A long press is a swipe that goes nowhere.
            Gesture::Hold((x, y), millis) => format!("input swipe {x} {y} {x} {y} {millis}"),
            Gesture::Drag((x, y), (ex, ey), millis) => {
                format!("input draganddrop {x} {y} {ex} {ey} {millis}")
            }
            Gesture::Swipe((x, y), (ex, ey), millis) => {
                format!("input swipe {x} {y} {ex} {ey} {millis}")
            }
        };
        self.shell(&command).map(drop)
    }

    fn keyevent(&mut self, code: u32) -> Result<(), Fail> {
        self.shell(&format!("input keyevent {code}")).map(drop)
    }
}

impl Screen for Phone<'_> {
    fn platform(&self) -> &'static str {
        "android"
    }

    fn displays(&mut self) -> Result<Vec<Display>, Fail> {
        let (width, height) = self.size()?;
        Ok(vec![Display {
            index: 0,
            x: 0,
            y: 0,
            width,
            height,
            main: true,
        }])
    }

    fn missing(&mut self) -> Vec<&'static str> {
        Vec::new()
    }

    fn capture(&mut self, _: &Display) -> Result<RgbImage, Fail> {
        // The wake is still to go: it runs right before the picture, which may then be too soon.
        let waking = self.wake_due;
        let mut image = self.pictured()?;
        if waking && image.as_raw().iter().all(|v| *v == 0) {
            self.pause(LIGHTS_MILLIS);
            image = self.pictured()?;
        }
        phone_memory::pictured(self.serial, image.dimensions());
        Ok(image)
    }

    fn elements(&mut self, _: &Display) -> Result<Vec<Element>, Fail> {
        let dump = self.run("exec-out", "uiautomator dump /dev/tty")?;
        let dump = String::from_utf8_lossy(&dump);
        if !dump.contains("<hierarchy") {
            return Err((
                "screen_failed",
                "the phone would not list this screen: look at the picture instead".into(),
            ));
        }
        Ok(phone_ui::parse(&dump))
    }

    fn fill(&mut self, _: usize, element: &Element, text: &str) -> Result<bool, Fail> {
        let (x, y) = element.middle();
        self.gesture(Gesture::Tap((x, y)))?;
        self.pause(KEYBOARD_MILLIS);
        // To the end, then delete what it held.
        self.keyevent(123)?;
        let held = match element.value.chars().count() {
            0 => UNKNOWN_HELD,
            n => n.min(MAX_CLEARED),
        };
        self.shell(&format!("input keyevent{}", " 67".repeat(held)))?;
        for (at, line) in text.split('\n').enumerate() {
            if at > 0 {
                self.keyevent(66)?;
            }
            if !line.is_empty() {
                self.text(line)?;
            }
        }
        Ok(true)
    }

    fn pointer(&mut self, _: (i32, i32), _: Option<Button>) -> Result<(), Fail> {
        // A phone has no pointer to move. A held finger's path is sent when it lifts.
        Ok(())
    }

    fn button(&mut self, at: (i32, i32), button: Button, down: bool, _: u8) -> Result<(), Fail> {
        match finger(&mut self.press, at, button, down)? {
            Some(gesture) => self.gesture(gesture),
            None => Ok(()),
        }
    }

    fn scroll(&mut self, at: (i32, i32), dx: i32, dy: i32) -> Result<(), Fail> {
        let size = self.size()?;
        match scrolled(at, dx, dy, size) {
            Some(gesture) => self.gesture(gesture),
            None => Ok(()),
        }
    }

    fn modifier(&mut self, modifier: Modifier, down: bool) -> Result<(), Fail> {
        if !down {
            self.mods.retain(|m| *m != modifier);
        } else if matches!(modifier, Modifier::Ctrl | Modifier::Cmd) {
            self.mods.push(modifier);
        } else {
            return Err(("invalid", "a phone takes no Alt or Shift".into()));
        }
        Ok(())
    }

    fn key(&mut self, key: Key, down: bool) -> Result<(), Fail> {
        if !down {
            return Ok(());
        }
        if !self.mods.is_empty() {
            return match key {
                Key::Char('c') => self.keyevent(278),
                Key::Char('x') => self.keyevent(277),
                Key::Char('v') => self.keyevent(279),
                _ => Err((
                    "invalid",
                    "on a phone only copy, cut and paste take Ctrl".into(),
                )),
            };
        }
        let code = match key {
            Key::Return => 66,
            Key::Tab => 61,
            // Escape is what Back is for.
            Key::Escape | Key::Back => 4,
            Key::HomeScreen => 3,
            Key::Recents => 187,
            Key::Wake => 224,
            Key::Lock => 223,
            Key::Backspace => 67,
            Key::Delete => 112,
            Key::Space => 62,
            Key::Up => 19,
            Key::Down => 20,
            Key::Left => 21,
            Key::Right => 22,
            Key::Home => 122,
            Key::End => 123,
            Key::PageUp => 92,
            Key::PageDown => 93,
            Key::Function(n) => 130 + u32::from(n),
            Key::Char(c) => return self.text(c.encode_utf8(&mut [0; 4])),
        };
        self.keyevent(code)
    }

    fn text(&mut self, text: &str) -> Result<(), Fail> {
        if !text.chars().all(|c| (' '..='~').contains(&c)) {
            return Err((
                "invalid",
                "typing on a phone through adb takes plain English characters only".into(),
            ));
        }
        for part in halves(text).into_iter().filter(|p| !p.is_empty()) {
            let word = quoted(&part.replace(' ', "%s"));
            self.shell(&format!("input text {word}"))?;
        }
        Ok(())
    }

    fn wake(&mut self) {
        // A dark screen pictures black. A locked phone stays locked.
        self.wake_due = !self.woken;
    }

    fn may(&mut self, action: Option<&Action>) -> Result<(), Fail> {
        let Some(guard) = self.guard else {
            return Ok(());
        };
        // Leaving an app is always allowed, so HQ can get out of one it may not touch.
        if let Some(Action::Key { key, mods }) = action
            && mods.is_empty()
            && key.is_phone_only()
        {
            return Ok(());
        }
        let front = self.shell("dumpsys window | grep -E 'mCurrentFocus|mFocusedApp'; true")?;
        guard(&front).map_err(|why| ("screen_denied", why))
    }
}
