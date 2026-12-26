//! The three methods, over whichever [`Screen`] this computer has.

use serde_json::{Value, json};

use crate::action::{self, Action, Button, Key, Modifier, Place};
use crate::{Display, Fail, Screen, picture};

/// Steps a drag takes between where it starts and ends, so an app sees it move.
const DRAG_STEPS: i32 = 12;

pub(crate) fn call(screen: &mut dyn Screen, method: &str, params: &Value) -> Result<Value, Fail> {
    match method {
        "screen.status" => status(screen),
        "screen.look" => look(screen, params),
        "screen.act" => act(screen, params),
        other => Err(("unknown_method", format!("no method {other:?}"))),
    }
}

fn status(screen: &mut dyn Screen) -> Result<Value, Fail> {
    let displays = screen.displays()?;
    let missing = screen.missing();
    let can_look = !displays.is_empty() && !missing.contains(&"screen_recording");
    let can_act =
        !displays.is_empty() && !missing.contains(&"accessibility") && !missing.contains(&"input");
    Ok(json!({
        "platform": screen.platform(),
        "supported": true,
        "displays": displays,
        "can_look": can_look,
        "can_act": can_act,
        "missing": missing,
    }))
}

/// The asked-for display, or the main one.
fn pick(screen: &mut dyn Screen, params: &Value) -> Result<Display, Fail> {
    let mut displays = screen.displays()?;
    let at = match params.get("display").and_then(Value::as_u64) {
        Some(asked) => displays.iter().position(|d| d.index as u64 == asked),
        None => displays
            .iter()
            .position(|d| d.main)
            .or_else(|| (!displays.is_empty()).then_some(0)),
    };
    match at {
        Some(at) => Ok(displays.swap_remove(at)),
        None => Err(("invalid", "that computer has no such display".into())),
    }
}

fn look(screen: &mut dyn Screen, params: &Value) -> Result<Value, Fail> {
    let number = |key: &str| params.get(key).and_then(Value::as_u64);
    let max_width = number("max_width")
        .map_or(picture::DEFAULT_WIDTH, |w| {
            w.min(u64::from(u32::MAX)) as u32
        })
        .clamp(picture::MIN_WIDTH, picture::MAX_WIDTH);
    let quality = number("quality")
        .map_or(picture::DEFAULT_QUALITY, |q| q.min(90) as u8)
        .max(20);
    let since = params.get("since").and_then(Value::as_str);
    screen.wake();
    screen.may(None)?;
    let display = pick(screen, params)?;
    let shot = match screen.encoded(&display, max_width, quality, since) {
        Some(shot) => shot?,
        None => picture::picture(screen.capture(&display)?, max_width, quality, since)?,
    };
    let mut out = json!({
        "display": display.index,
        "width": shot.width,
        "height": shot.height,
        "etag": shot.etag,
        "unchanged": shot.jpeg_b64.is_none(),
    });
    if let Some(jpeg) = shot.jpeg_b64 {
        out["jpeg_b64"] = json!(jpeg);
    }
    Ok(out)
}

fn point(display: &Display, at: Place) -> (i32, i32) {
    let along = |from: i32, size: u32, part: f64| {
        from + (part * f64::from(size.saturating_sub(1))).round() as i32
    };
    (
        along(display.x, display.width, at.x),
        along(display.y, display.height, at.y),
    )
}

fn act(screen: &mut dyn Screen, params: &Value) -> Result<Value, Fail> {
    let actions = action::parse(params)?;
    let phone_key = |a: &Action| matches!(a, Action::Key { key, .. } if key.is_phone_only());
    if screen.platform() != "android" && actions.iter().any(phone_key) {
        return Err(("invalid", "that key is only on a phone".into()));
    }
    if screen.missing().contains(&"accessibility") {
        return Err((
            "accessibility_permission",
            "HQ is not allowed to control this computer yet. On the Mac: System Settings, Privacy \
             and Security, Accessibility, then turn on hq."
                .into(),
        ));
    }
    screen.wake();
    let display = pick(screen, params)?;
    for (done, action) in actions.iter().enumerate() {
        let mut held = Held::default();
        let result = screen
            .may(Some(action))
            .and_then(|()| perform(screen, &display, action, &mut held));
        // Always, also after a failure: nothing HQ pressed stays down.
        let released = held.release(screen);
        if let Err((code, message)) = result.and(released) {
            return Err((
                code,
                format!("{message} ({done} of {} actions were done)", actions.len()),
            ));
        }
        screen.pause(30);
    }
    Ok(json!({ "done": actions.len() }))
}

/// What is pressed right now.
#[derive(Default)]
struct Held {
    mods: Vec<Modifier>,
    button: Option<((i32, i32), Button, u8)>,
    key: Option<Key>,
}

impl Held {
    fn hold(&mut self, screen: &mut dyn Screen, mods: &[Modifier]) -> Result<(), Fail> {
        for m in mods {
            self.mods.push(*m);
            screen.modifier(*m, true)?;
        }
        Ok(())
    }

    fn release(&mut self, screen: &mut dyn Screen) -> Result<(), Fail> {
        let mut result = Ok(());
        if let Some((at, button, count)) = self.button.take() {
            result = result.and(screen.button(at, button, false, count));
        }
        if let Some(key) = self.key.take() {
            result = result.and(screen.key(key, false));
        }
        while let Some(m) = self.mods.pop() {
            result = result.and(screen.modifier(m, false));
        }
        result
    }
}

fn press_key(screen: &mut dyn Screen, key: Key, held: &mut Held) -> Result<(), Fail> {
    held.key = Some(key);
    screen.key(key, true)?;
    screen.pause(10);
    screen.key(key, false)?;
    held.key = None;
    Ok(())
}

fn perform(
    screen: &mut dyn Screen,
    display: &Display,
    action: &Action,
    held: &mut Held,
) -> Result<(), Fail> {
    match action {
        Action::Move { at } => screen.pointer(point(display, *at), None),
        Action::Click {
            at,
            button,
            first,
            count,
            mods,
        } => {
            let at = point(display, *at);
            screen.pointer(at, None)?;
            held.hold(screen, mods)?;
            for n in *first..*first + *count {
                held.button = Some((at, *button, n));
                screen.button(at, *button, true, n)?;
                screen.pause(20);
                screen.button(at, *button, false, n)?;
                held.button = None;
                screen.pause(40);
            }
            Ok(())
        }
        Action::Drag { from, to, button } => {
            let (from, to) = (point(display, *from), point(display, *to));
            screen.pointer(from, None)?;
            held.button = Some((from, *button, 1));
            screen.button(from, *button, true, 1)?;
            screen.pause(60);
            for step in 1..=DRAG_STEPS {
                let at = (
                    from.0 + (to.0 - from.0) * step / DRAG_STEPS,
                    from.1 + (to.1 - from.1) * step / DRAG_STEPS,
                );
                held.button = Some((at, *button, 1));
                screen.pointer(at, Some(*button))?;
                screen.pause(10);
            }
            screen.pause(60);
            Ok(())
        }
        Action::Scroll { at, dx, dy } => {
            let at = point(display, *at);
            screen.pointer(at, None)?;
            screen.scroll(at, *dx, *dy)
        }
        Action::Type { text } => {
            let mut rest = text.as_str();
            while !rest.is_empty() {
                let end = rest.find(['\n', '\t']).unwrap_or(rest.len());
                if end > 0 {
                    screen.text(&rest[..end])?;
                }
                rest = &rest[end..];
                if let Some(c) = rest.chars().next() {
                    let key = if c == '\n' { Key::Return } else { Key::Tab };
                    press_key(screen, key, held)?;
                    rest = &rest[1..];
                }
            }
            Ok(())
        }
        Action::Key { key, mods } => {
            held.hold(screen, mods)?;
            press_key(screen, *key, held)
        }
    }
}

/// A computer with no screen to drive: `open` always fails on it, so nothing here ever runs.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) enum Unsupported {}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
impl Screen for Unsupported {
    fn platform(&self) -> &'static str {
        match *self {}
    }
    fn displays(&mut self) -> Result<Vec<Display>, Fail> {
        match *self {}
    }
    fn missing(&mut self) -> Vec<&'static str> {
        match *self {}
    }
    fn capture(&mut self, _: &Display) -> Result<image::RgbImage, Fail> {
        match *self {}
    }
    fn pointer(&mut self, _: (i32, i32), _: Option<Button>) -> Result<(), Fail> {
        match *self {}
    }
    fn button(&mut self, _: (i32, i32), _: Button, _: bool, _: u8) -> Result<(), Fail> {
        match *self {}
    }
    fn scroll(&mut self, _: (i32, i32), _: i32, _: i32) -> Result<(), Fail> {
        match *self {}
    }
    fn modifier(&mut self, _: Modifier, _: bool) -> Result<(), Fail> {
        match *self {}
    }
    fn key(&mut self, _: Key, _: bool) -> Result<(), Fail> {
        match *self {}
    }
    fn text(&mut self, _: &str) -> Result<(), Fail> {
        match *self {}
    }
}
