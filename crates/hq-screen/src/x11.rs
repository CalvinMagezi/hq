//! Linux desktops over X11: the root window for pictures, XTEST for the pointer and keys.
//! Wayland sessions are not covered: an X client there sees only other X clients.

use std::time::{Duration, Instant};

use image::{Rgb, RgbImage};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux,
    EventMask, ImageFormat, ImageOrder, InputFocus, MapState, StackMode, Window, WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use crate::{Button, Display, Fail, Key, Modifier, Screen, private};

const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
const MOTION: u8 = 6;

const SHIFT_L: u32 = 0xffe1;
/// How long apps get to learn a remapped key before it is pressed, and before it is put back.
const REMAP_MILLIS: u64 = 30;

pub(crate) struct X11 {
    conn: RustConnection,
    root: Window,
    screen: usize,
}

fn failed(e: impl std::fmt::Display) -> Fail {
    ("screen_failed", format!("the X display said no: {e}"))
}

/// How long the program that owns the clipboard gets to hand it over.
const CLIPBOARD_WAIT: Duration = Duration::from_secs(2);
/// The most of it asked for, in four-byte units.
const CLIPBOARD_UNITS: u32 = 64 * 1024;

impl X11 {
    /// The CLIPBOARD selection as text: the program that copied it is asked to write it onto a
    /// window of ours.
    fn selection(&self) -> Result<String, Fail> {
        let atom = |name: &str| -> Result<u32, Fail> {
            Ok(self
                .conn
                .intern_atom(false, name.as_bytes())
                .map_err(failed)?
                .reply()
                .map_err(failed)?
                .atom)
        };
        let (clipboard, utf8, into, incr) = (
            atom("CLIPBOARD")?,
            atom("UTF8_STRING")?,
            atom("HQ_COPIED")?,
            atom("INCR")?,
        );
        let window = self.conn.generate_id().map_err(failed)?;
        self.conn
            .create_window(
                0,
                window,
                self.root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                0,
                &CreateWindowAux::new(),
            )
            .map_err(failed)?;
        self.conn
            .convert_selection(window, clipboard, utf8, into, x11rb::CURRENT_TIME)
            .map_err(failed)?;
        self.conn.flush().map_err(failed)?;
        let until = Instant::now() + CLIPBOARD_WAIT;
        let answered = loop {
            match self.conn.poll_for_event().map_err(failed)? {
                Some(Event::SelectionNotify(e)) if e.requestor == window => break Some(e.property),
                Some(_) => {}
                None if Instant::now() >= until => break None,
                None => std::thread::sleep(Duration::from_millis(10)),
            }
        };
        let text = match answered {
            Some(property) if property != x11rb::NONE => {
                let got = self
                    .conn
                    .get_property(true, window, property, AtomEnum::ANY, 0, CLIPBOARD_UNITS)
                    .map_err(failed)?
                    .reply()
                    .map_err(failed)?;
                if got.type_ == incr {
                    return Err(("screen_failed", "what was copied is too big to send".into()));
                }
                String::from_utf8_lossy(&got.value).into_owned()
            }
            // Nothing has been copied, or it is not text.
            _ => String::new(),
        };
        self.conn.destroy_window(window).map_err(failed)?;
        self.sync()?;
        Ok(text)
    }

    pub(crate) fn open() -> Result<Self, Fail> {
        let (conn, screen) = x11rb::connect(None).map_err(|e| {
            (
                "display",
                format!("HQ found no X display on this computer ({e})"),
            )
        })?;
        let root = conn.setup().roots[screen].root;
        Ok(Self { conn, root, screen })
    }

    fn sync(&self) -> Result<(), Fail> {
        self.conn
            .get_input_focus()
            .map_err(failed)?
            .reply()
            .map(drop)
            .map_err(failed)
    }

    fn input(&self, kind: u8, detail: u8, x: i32, y: i32) -> Result<(), Fail> {
        let clamp = |v: i32| v.clamp(0, i32::from(i16::MAX)) as i16;
        self.conn
            .xtest_fake_input(kind, detail, 0, self.root, clamp(x), clamp(y), 0)
            .map_err(failed)?;
        self.sync()
    }

    /// The app a window belongs to, whether it or something in it has the keyboard, and the
    /// window that carries the app's name. A window manager's frame carries no name of its own:
    /// the app's window is inside it.
    fn app_of(&self, window: Window, focus: Window, depth: u8) -> (Option<String>, bool, Window) {
        let class = self
            .conn
            .get_property(false, window, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 64)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|reply| {
                // The instance name, then the class name, each ended by a zero byte.
                let names: Vec<String> = reply
                    .value
                    .split(|b| *b == 0)
                    .filter(|n| !n.is_empty())
                    .map(|n| String::from_utf8_lossy(n).into_owned())
                    .collect();
                let private = names.iter().find(|n| private::is_private(n));
                private.or(names.last()).cloned()
            });
        let mut found = (class, window == focus, window);
        if depth == 0 {
            return found;
        }
        let children = self
            .conn
            .query_tree(window)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|reply| reply.children)
            .unwrap_or_default();
        for child in children {
            let (class, focused, named) = self.app_of(child, focus, depth - 1);
            let private = class.as_deref().is_some_and(private::is_private);
            if (found.0.is_none() && class.is_some()) || private {
                found.0 = class.or(found.0);
                found.2 = named;
            }
            found.1 |= focused;
        }
        found
    }

    /// The keyboard as the server has it: first keycode, keysyms per keycode, keysyms.
    fn keymap(&self) -> Result<(u8, usize, Vec<u32>), Fail> {
        let setup = self.conn.setup();
        let (first, last) = (setup.min_keycode, setup.max_keycode);
        let reply = self
            .conn
            .get_keyboard_mapping(first, last - first + 1)
            .map_err(failed)?
            .reply()
            .map_err(failed)?;
        Ok((
            first,
            usize::from(reply.keysyms_per_keycode.max(1)),
            reply.keysyms,
        ))
    }

    /// The key that types `keysym`, and whether Shift must be held for it.
    fn find(&self, keysym: u32) -> Result<Option<(u8, bool)>, Fail> {
        let (first, per, syms) = self.keymap()?;
        for level in 0..per.min(2) {
            for (at, key) in syms.chunks(per).enumerate() {
                if key.get(level) == Some(&keysym) {
                    return Ok(Some((first + at as u8, level == 1)));
                }
            }
        }
        Ok(None)
    }

    /// A keycode nothing is bound to, to borrow for a character the keyboard cannot type.
    fn spare(&self) -> Result<u8, Fail> {
        let (first, per, syms) = self.keymap()?;
        syms.chunks(per)
            .enumerate()
            .rev()
            .find(|(_, key)| key.iter().all(|s| *s == 0))
            .map(|(at, _)| first + at as u8)
            .ok_or_else(|| {
                (
                    "screen_failed",
                    "the keyboard has no spare key to type that character".into(),
                )
            })
    }

    fn bind(&self, code: u8, keysym: u32) -> Result<(), Fail> {
        self.conn
            .change_keyboard_mapping(1, code, 2, &[keysym, keysym])
            .map_err(failed)?;
        self.sync()
    }

    fn tap(&self, code: u8) -> Result<(), Fail> {
        self.input(KEY_PRESS, code, 0, 0)?;
        self.input(KEY_RELEASE, code, 0, 0)
    }

    fn type_keysym(&mut self, keysym: u32) -> Result<(), Fail> {
        match self.find(keysym)? {
            Some((code, false)) => self.tap(code),
            Some((code, true)) => {
                let (shift, _) = self.find(SHIFT_L)?.ok_or_else(|| {
                    ("screen_failed", "the keyboard has no Shift key".to_string())
                })?;
                self.input(KEY_PRESS, shift, 0, 0)?;
                let typed = self.tap(code);
                self.input(KEY_RELEASE, shift, 0, 0)?;
                typed
            }
            None => {
                let code = self.spare()?;
                self.bind(code, keysym)?;
                self.pause(REMAP_MILLIS);
                let typed = self.tap(code);
                self.pause(REMAP_MILLIS);
                self.bind(code, 0)?;
                typed
            }
        }
    }

    /// Draws an arrow where the pointer is: `GetImage` leaves the pointer out.
    fn draw_pointer(&self, image: &mut RgbImage, display: &Display) -> Result<(), Fail> {
        let at = self
            .conn
            .query_pointer(self.root)
            .map_err(failed)?
            .reply()
            .map_err(failed)?;
        let x = i32::from(at.root_x) - display.x;
        let y = i32::from(at.root_y) - display.y;
        for row in 0..18i32 {
            let width = if row < 13 { row * 2 / 3 + 1 } else { 18 - row };
            for col in 0..width {
                let edge = col == 0 || col == width - 1 || row == 17;
                let color = if edge {
                    Rgb([0, 0, 0])
                } else {
                    Rgb([255, 255, 255])
                };
                let (px, py) = (x + col, y + row);
                if px >= 0 && py >= 0 && (px as u32) < image.width() && (py as u32) < image.height()
                {
                    image.put_pixel(px as u32, py as u32, color);
                }
            }
        }
        Ok(())
    }
}

fn button_code(button: Button) -> u8 {
    match button {
        Button::Left => 1,
        Button::Middle => 2,
        Button::Right => 3,
    }
}

fn modifier_keysym(modifier: Modifier) -> u32 {
    match modifier {
        Modifier::Shift => SHIFT_L,
        Modifier::Ctrl => 0xffe3,
        Modifier::Alt => 0xffe9,
        Modifier::Cmd => 0xffeb,
    }
}

fn char_keysym(c: char) -> u32 {
    let code = u32::from(c);
    // Latin-1 keysyms are the character's own number; the rest carry a Unicode marker.
    if (0x20..=0x7e).contains(&code) || (0xa0..=0xff).contains(&code) {
        code
    } else {
        0x0100_0000 | code
    }
}

fn key_keysym(key: Key) -> u32 {
    match key {
        Key::Return => 0xff0d,
        Key::Tab => 0xff09,
        Key::Escape => 0xff1b,
        Key::Backspace => 0xff08,
        Key::Delete => 0xffff,
        Key::Space => 0x20,
        Key::Left => 0xff51,
        Key::Up => 0xff52,
        Key::Right => 0xff53,
        Key::Down => 0xff54,
        Key::Home => 0xff50,
        Key::End => 0xff57,
        Key::PageUp => 0xff55,
        Key::PageDown => 0xff56,
        Key::Function(n) => 0xffbe + u32::from(n) - 1,
        // A phone's keys, refused before they get here.
        Key::Back | Key::HomeScreen | Key::Recents | Key::Wake | Key::Lock => 0,
        Key::Char(c) => char_keysym(c),
    }
}

impl Screen for X11 {
    fn read_picture(&mut self, picture: &RgbImage) -> Option<Result<(String, u32), Fail>> {
        crate::tesseract::program().map(|p| crate::tesseract::run(p, picture))
    }

    fn windows(&mut self) -> Result<Vec<private::Window>, Fail> {
        let tree = self
            .conn
            .query_tree(self.root)
            .map_err(failed)?
            .reply()
            .map_err(failed)?;
        let mut focus = self
            .conn
            .get_input_focus()
            .map_err(failed)?
            .reply()
            .map_err(failed)?
            .focus;
        // "Wherever the pointer is", which a bare X server starts with.
        if focus == u32::from(InputFocus::POINTER_ROOT) {
            let pointed = self.conn.query_pointer(self.root).map_err(failed)?;
            focus = pointed.reply().map_err(failed)?.child;
        }
        let mut windows = Vec::new();
        // The server lists them back to front. One that closes while it is asked about is left out.
        for window in tree.children.into_iter().rev() {
            let attributes = self.conn.get_window_attributes(window).map_err(failed)?;
            let geometry = self.conn.get_geometry(window).map_err(failed)?;
            let (Ok(attributes), Ok(geometry)) = (attributes.reply(), geometry.reply()) else {
                continue;
            };
            if attributes.map_state != MapState::VIEWABLE
                || attributes.class == WindowClass::INPUT_ONLY
            {
                continue;
            }
            let (app, focused, named) = self.app_of(window, focus, 3);
            let edge = u32::from(geometry.border_width) * 2;
            windows.push(private::Window {
                app: app.unwrap_or_default(),
                x: i32::from(geometry.x),
                y: i32::from(geometry.y),
                width: u32::from(geometry.width) + edge,
                height: u32::from(geometry.height) + edge,
                solid: !attributes.override_redirect,
                focused,
                covers: true,
                id: u64::from(named),
                pid: 0,
            });
        }
        Ok(windows)
    }

    /// Asks the window manager for it, and does it itself where there is none.
    fn bring(&mut self, _: &str, window: Option<&private::Window>) -> Result<(), Fail> {
        let Some(window) = window.and_then(|w| Window::try_from(w.id).ok()) else {
            return Err((
                "unsupported",
                "HQ cannot open an app on this computer".into(),
            ));
        };
        let active = self
            .conn
            .intern_atom(false, b"_NET_ACTIVE_WINDOW")
            .map_err(failed)?
            .reply()
            .map_err(failed)?
            .atom;
        // Source 2: asked by a tool the person uses, not by the app itself.
        let ask = ClientMessageEvent::new(32, window, active, [2, x11rb::CURRENT_TIME, 0, 0, 0]);
        let managers = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        self.conn
            .send_event(false, self.root, managers, ask)
            .map_err(failed)?;
        let above = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
        self.conn.configure_window(window, &above).map_err(failed)?;
        self.conn
            .set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME)
            .map_err(failed)?;
        self.sync()
    }

    fn can_copy(&self) -> bool {
        true
    }

    fn copied(&mut self) -> Result<String, Fail> {
        self.selection()
    }

    fn platform(&self) -> &'static str {
        "linux-x11"
    }

    fn displays(&mut self) -> Result<Vec<Display>, Fail> {
        let monitors = self
            .conn
            .randr_get_monitors(self.root, true)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| reply.monitors)
            .unwrap_or_default();
        let mut displays: Vec<Display> = monitors
            .iter()
            .filter(|m| m.width > 0 && m.height > 0)
            .enumerate()
            .map(|(index, m)| Display {
                index,
                x: i32::from(m.x),
                y: i32::from(m.y),
                width: u32::from(m.width),
                height: u32::from(m.height),
                main: m.primary,
            })
            .collect();
        if displays.is_empty() {
            let screen = &self.conn.setup().roots[self.screen];
            displays.push(Display {
                index: 0,
                x: 0,
                y: 0,
                width: u32::from(screen.width_in_pixels),
                height: u32::from(screen.height_in_pixels),
                main: true,
            });
        }
        Ok(displays)
    }

    fn missing(&mut self) -> Vec<&'static str> {
        let xtest = self
            .conn
            .xtest_get_version(2, 2)
            .ok()
            .and_then(|c| c.reply().ok());
        if xtest.is_some() {
            Vec::new()
        } else {
            vec!["input"]
        }
    }

    fn capture(&mut self, display: &Display) -> Result<RgbImage, Fail> {
        let (width, height) = (display.width as u16, display.height as u16);
        let reply = self
            .conn
            .get_image(
                ImageFormat::Z_PIXMAP,
                self.root,
                display.x as i16,
                display.y as i16,
                width,
                height,
                !0,
            )
            .map_err(failed)?
            .reply()
            .map_err(failed)?;
        let setup = self.conn.setup();
        let bits = setup
            .pixmap_formats
            .iter()
            .find(|f| f.depth == reply.depth)
            .map(|f| f.bits_per_pixel);
        let (w, h) = (u32::from(width), u32::from(height));
        if bits != Some(32) || reply.data.len() < (w * h * 4) as usize {
            return Err((
                "capture_failed",
                format!("HQ cannot read a {}-bit screen yet", reply.depth),
            ));
        }
        let little = setup.image_byte_order == ImageOrder::LSB_FIRST;
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for px in reply.data.as_chunks::<4>().0.iter().take((w * h) as usize) {
            if little {
                rgb.extend_from_slice(&[px[2], px[1], px[0]]);
            } else {
                rgb.extend_from_slice(&[px[1], px[2], px[3]]);
            }
        }
        let mut image = RgbImage::from_raw(w, h, rgb)
            .ok_or(("capture_failed", "the picture came back short".to_string()))?;
        self.draw_pointer(&mut image, display)?;
        Ok(image)
    }

    fn pointer_at(&mut self) -> Option<(i32, i32)> {
        let at = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
        Some((i32::from(at.root_x), i32::from(at.root_y)))
    }

    fn watch(&mut self) -> Option<&'static std::sync::Mutex<crate::takeover::Watch>> {
        Some(&crate::takeover::COMPUTER)
    }

    fn pointer(&mut self, at: (i32, i32), _held: Option<Button>) -> Result<(), Fail> {
        self.input(MOTION, 0, at.0, at.1)
    }

    fn button(
        &mut self,
        _at: (i32, i32),
        button: Button,
        down: bool,
        _count: u8,
    ) -> Result<(), Fail> {
        let kind = if down { BUTTON_PRESS } else { BUTTON_RELEASE };
        self.input(kind, button_code(button), 0, 0)
    }

    fn scroll(&mut self, _at: (i32, i32), dx: i32, dy: i32) -> Result<(), Fail> {
        // X scrolls by clicking buttons: 4 up, 5 down, 6 left, 7 right.
        for (lines, back, on) in [(dy, 4u8, 5u8), (dx, 6, 7)] {
            let button = if lines < 0 { back } else { on };
            for _ in 0..lines.unsigned_abs() {
                self.input(BUTTON_PRESS, button, 0, 0)?;
                self.input(BUTTON_RELEASE, button, 0, 0)?;
            }
        }
        Ok(())
    }

    fn modifier(&mut self, modifier: Modifier, down: bool) -> Result<(), Fail> {
        let (code, _) = self
            .find(modifier_keysym(modifier))?
            .ok_or(("screen_failed", "the keyboard has no such key".to_string()))?;
        self.input(if down { KEY_PRESS } else { KEY_RELEASE }, code, 0, 0)
    }

    fn key(&mut self, key: Key, down: bool) -> Result<(), Fail> {
        let (code, _) = self
            .find(key_keysym(key))?
            .ok_or(("screen_failed", "the keyboard has no such key".to_string()))?;
        self.input(if down { KEY_PRESS } else { KEY_RELEASE }, code, 0, 0)
    }

    fn text(&mut self, text: &str) -> Result<(), Fail> {
        for c in text.chars() {
            self.type_keysym(char_keysym(c))?;
        }
        Ok(())
    }
}
