//! The screen of the Android phone HQ itself runs on, through the HQ app's own screen service (an
//! accessibility service the owner turns on). No computer and no `adb`: the app takes the picture
//! and makes the gestures, and it decides for itself what HQ is kept out of.
//!
//! The app is asked one thing at a time over [`AppLink`], as a JSON object with an `op`. Every
//! request says whether it is the owner's own (`owner`), so a caller that forgets gets the guard.

use base64::Engine;
use image::RgbImage;
use serde_json::{Value, json};

use crate::action::{Button, Key, Modifier};
use crate::phone::{Gesture, finger, scrolled};
use crate::picture::{self, Picture};
use crate::{Display, Fail, Screen, TURN, run};

/// One request to the app and its answer.
pub trait AppLink {
    fn ask(&self, request: Value) -> Result<Value, Fail>;
}

/// Answers `screen.status`, `screen.look` and `screen.act` for the phone HQ runs on. `owner` is
/// true only for the owner's own requests, which the app does not keep out of any app.
pub fn call_app(
    link: &dyn AppLink,
    method: &str,
    params: &Value,
    owner: bool,
) -> Result<Value, Fail> {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let mut screen = AppScreen {
        link,
        owner,
        size: None,
        press: None,
        ctrl: false,
    };
    run::call(&mut screen, method, params)
}

struct AppScreen<'a> {
    link: &'a dyn AppLink,
    owner: bool,
    size: Option<(u32, u32)>,
    press: Option<((i32, i32), Button)>,
    ctrl: bool,
}

/// The app's name for a key, for the ones a phone has.
fn key_name(key: Key) -> Option<&'static str> {
    Some(match key {
        Key::Return => "return",
        Key::Backspace => "backspace",
        Key::Delete => "delete",
        // Escape is what Back is for.
        Key::Escape | Key::Back => "back",
        Key::HomeScreen => "homescreen",
        Key::Recents => "recents",
        Key::Wake => "wake",
        Key::Up => "up",
        Key::Down => "down",
        Key::Left => "left",
        Key::Right => "right",
        Key::Home => "home",
        Key::End => "end",
        Key::PageUp => "pageup",
        Key::PageDown => "pagedown",
        Key::Tab => "tab",
        Key::Space | Key::Char(_) | Key::Function(_) => return None,
    })
}

impl AppScreen<'_> {
    fn send(&self, mut request: Value) -> Result<Value, Fail> {
        request["owner"] = json!(self.owner);
        self.link.ask(request)
    }

    fn size(&mut self) -> Result<(u32, u32), Fail> {
        if let Some(size) = self.size {
            return Ok(size);
        }
        let status = self.send(json!({ "op": "status" }))?;
        let side = |key: &str| {
            status
                .get(key)
                .and_then(Value::as_u64)
                .filter(|v| (1..=16_384).contains(v))
                .map(|v| v as u32)
        };
        let size = side("width").zip(side("height")).ok_or((
            "display",
            "the phone did not say how big its screen is".to_string(),
        ))?;
        self.size = Some(size);
        Ok(size)
    }

    fn gesture(&self, gesture: Gesture) -> Result<(), Fail> {
        let request = match gesture {
            Gesture::Tap((x, y)) => json!({ "op": "tap", "x": x, "y": y }),
            Gesture::Hold((x, y), ms) => json!({ "op": "hold", "x": x, "y": y, "ms": ms }),
            Gesture::Drag((x, y), (to_x, to_y), ms) => {
                json!({ "op": "drag", "x": x, "y": y, "to_x": to_x, "to_y": to_y, "ms": ms })
            }
            Gesture::Swipe((x, y), (to_x, to_y), ms) => {
                json!({ "op": "swipe", "x": x, "y": y, "to_x": to_x, "to_y": to_y, "ms": ms })
            }
        };
        self.send(request).map(drop)
    }

    fn press(&self, name: &str) -> Result<(), Fail> {
        self.send(json!({ "op": "key", "key": name })).map(drop)
    }
}

impl Screen for AppScreen<'_> {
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
        // The app sends its pictures encoded, through `encoded`.
        Err(("capture_failed", "the phone sends encoded pictures".into()))
    }

    fn encoded(
        &mut self,
        _: &Display,
        max_width: u32,
        quality: u8,
        since: Option<&str>,
    ) -> Option<Result<Picture, Fail>> {
        let ask = json!({ "op": "screenshot", "max_width": max_width, "quality": quality });
        Some(self.send(ask).and_then(|answer| {
            let bad = || ("capture_failed", "the phone sent no picture".to_string());
            let jpeg = answer
                .get("jpeg_b64")
                .and_then(Value::as_str)
                .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok())
                .ok_or_else(bad)?;
            let side = |key: &str| {
                answer
                    .get(key)
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or_else(bad)
            };
            picture::ready(&jpeg, side("width")?, side("height")?, since)
        }))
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
        match modifier {
            Modifier::Ctrl | Modifier::Cmd => self.ctrl = down,
            _ if down => return Err(("invalid", "a phone takes no Alt or Shift".into())),
            _ => {}
        }
        Ok(())
    }

    fn key(&mut self, key: Key, down: bool) -> Result<(), Fail> {
        if !down {
            return Ok(());
        }
        if self.ctrl {
            return self.press(match key {
                Key::Char('a') => "select_all",
                Key::Char('c') => "copy",
                Key::Char('x') => "cut",
                Key::Char('v') => "paste",
                _ => {
                    return Err((
                        "invalid",
                        "on a phone only select all, copy, cut and paste take Ctrl".into(),
                    ));
                }
            });
        }
        match key {
            Key::Space => self.text(" "),
            Key::Char(c) => self.text(c.encode_utf8(&mut [0; 4])),
            other => match key_name(other) {
                Some(name) => self.press(name),
                None => Err(("invalid", "a phone has no such key".into())),
            },
        }
    }

    fn text(&mut self, text: &str) -> Result<(), Fail> {
        self.send(json!({ "op": "text", "text": text })).map(drop)
    }

    fn wake(&mut self) {
        // A dark screen pictures black. A locked phone stays locked.
        let _ = self.send(json!({ "op": "wake" }));
    }
}
