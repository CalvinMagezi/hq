//! The methods, over whichever [`Screen`] this computer has.

use std::sync::atomic::AtomicU32;
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::{Value, json};

use crate::action::{self, Action, Button, Key, Modifier, Place};
use crate::only::{Only, View};
use crate::{
    Display, Element, Fail, Named, Screen, elements, live, ocr, permissions, picture, private,
    unlock,
};

/// Longest copied text sent to the owner.
const MAX_COPIED_CHARS: usize = 20_000;
/// Wrong unlocks in a row, for as long as the host runs.
static STRIKES: AtomicU32 = AtomicU32::new(0);
/// How often, and how long apart, a display that was just woken is looked for again.
const WAKE_TRIES: u32 = 8;
const WAKE_WAIT_MS: u64 = 500;
/// Steps a drag takes between where it starts and ends, so an app sees it move.
const DRAG_STEPS: i32 = 12;
/// How long a name that is not there yet, or is still greyed out, is waited for before a step by
/// name gives up: the click just before it often opens or enables what it names. A host's call
/// has well under a minute in all.
const APPEARS: Duration = Duration::from_millis(2500);
const APPEARS_TRIES: u32 = 6;
const APPEARS_PAUSE_MS: u64 = 400;

pub(crate) fn call(screen: &mut dyn Screen, method: &str, params: &Value) -> Result<Value, Fail> {
    match method {
        "screen.status" => status(screen),
        "screen.look" => look(screen, params),
        "screen.act" => act(screen, params, None),
        "screen.ui" => ui(screen, params),
        "screen.app_look" => Only::of(params).and_then(|only| app_look(screen, params, &only)),
        "screen.app_act" => Only::of(params).and_then(|only| act(screen, params, Some(&only))),
        "screen.app_ui" => Only::of(params).and_then(|only| app_ui(screen, params, &only)),
        "screen.clipboard" => owner(params).and_then(|()| clipboard(screen)),
        "screen.unlock" => owner(params).and_then(|()| unlock::unlock(screen, &STRIKES)),
        "screen.unlock_set" => unlock::store(screen, params, &STRIKES),
        "screen.unlock_forget" => unlock::forget(screen),
        other => Err(("unknown_method", format!("no method {other:?}"))),
    }
}

/// Only the owner's own request: what was copied may be a password, and unlocking is theirs alone.
fn owner(params: &Value) -> Result<(), Fail> {
    if params.get("owner").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    Err((
        "owner_only",
        "only the owner can do that, not while HQ is using a screen".into(),
    ))
}

fn clipboard(screen: &mut dyn Screen) -> Result<Value, Fail> {
    let text = screen.copied()?;
    let cut = text.chars().count() > MAX_COPIED_CHARS;
    let text: String = text.chars().take(MAX_COPIED_CHARS).collect();
    Ok(json!({ "text": text, "cut": cut }))
}

fn status(screen: &mut dyn Screen) -> Result<Value, Fail> {
    let displays = screen.displays()?;
    let missing = screen.missing();
    // A status never wakes anything: a display that is only asleep can still be looked at.
    let asleep = displays.is_empty() && screen.asleep();
    let there = !displays.is_empty() || asleep;
    let can_look = there && !missing.contains(&"screen_recording");
    let can_act = there && !missing.contains(&"accessibility") && !missing.contains(&"input");
    let mut out = json!({
        "platform": screen.platform(),
        "supported": true,
        "displays": displays,
        "can_look": can_look,
        "can_act": can_act,
        "missing": missing,
        "can_copy": screen.can_copy(),
        "unlock": screen.lock().is_some_and(|lock| lock.is_set()),
    });
    let program = permissions::this_program();
    if let Some(fix) = permissions::permission_fix(&missing, program.as_deref()) {
        out["fix"] = json!(fix);
    }
    // Left out where the system will not say: never a guess.
    if let Some(locked) = screen.lock().and_then(|lock| lock.locked()) {
        out["locked"] = json!(locked);
    }
    if let Some(idle) = screen.idle_secs() {
        out["idle_secs"] = json!(idle);
    }
    if asleep {
        out["note"] = json!("The display is asleep; looking wakes it.");
    } else if displays.is_empty() {
        out["note"] = json!(screen.no_display());
    }
    Ok(out)
}

/// The displays, after waiting a moment for one that was asleep.
pub(crate) fn displays(screen: &mut dyn Screen) -> Result<Vec<Display>, Fail> {
    let mut displays = screen.displays()?;
    // A display that was asleep takes a moment to come back after the wake.
    for _ in 0..WAKE_TRIES {
        if !displays.is_empty() {
            break;
        }
        screen.pause(WAKE_WAIT_MS);
        displays = screen.displays()?;
    }
    if displays.is_empty() {
        return Err(("display", screen.no_display()));
    }
    Ok(displays)
}

/// The asked-for display, or the main one.
fn pick(screen: &mut dyn Screen, params: &Value) -> Result<Display, Fail> {
    let mut displays = displays(screen)?;
    let asked = params.get("display").and_then(Value::as_u64);
    let at = match asked {
        Some(asked) => displays.iter().position(|d| d.index as u64 == asked),
        None => Some(displays.iter().position(|d| d.main).unwrap_or(0)),
    };
    match at {
        Some(at) => Ok(displays.swap_remove(at)),
        None => Err((
            "invalid",
            format!(
                "that computer has no display {}: it has {}, and 0 is the first. Leave `display` out for the main one.",
                asked.unwrap_or_default(),
                displays.len()
            ),
        )),
    }
}

/// How wide, and how good, the picture asked for is.
fn size_asked(params: &Value) -> (u32, u8) {
    let number = |key: &str| params.get(key).and_then(Value::as_u64);
    let max_width = number("max_width")
        .map_or(picture::DEFAULT_WIDTH, |w| {
            w.min(u64::from(u32::MAX)) as u32
        })
        .clamp(picture::MIN_WIDTH, picture::MAX_WIDTH);
    let quality = number("quality")
        .map_or(picture::DEFAULT_QUALITY, |q| q.min(90) as u8)
        .max(20);
    (max_width, quality)
}

fn answer(display: usize, shot: picture::Picture) -> Value {
    let mut out = json!({
        "display": display,
        "width": shot.width,
        "height": shot.height,
        "etag": shot.etag,
        "unchanged": shot.jpeg_b64.is_none(),
    });
    if let Some(jpeg) = shot.jpeg_b64 {
        out["jpeg_b64"] = json!(jpeg);
    }
    out
}

/// One app's picture. Never live, and never the owner's: theirs is the whole screen.
fn app_look(screen: &mut dyn Screen, params: &Value, only: &Only) -> Result<Value, Fail> {
    let (max_width, quality) = size_asked(params);
    let since = params.get("since").and_then(Value::as_str);
    screen.wake();
    screen.may(None)?;
    let view = only.view(screen, params)?;
    let image = only.picture(screen, &view)?;
    let shot = picture::picture(image, max_width, quality, since)?;
    let mut out = answer(view.area.index, shot);
    out["app"] = json!(only.name());
    Ok(out)
}

fn look(screen: &mut dyn Screen, params: &Value) -> Result<Value, Fail> {
    let (max_width, quality) = size_asked(params);
    let since = params.get("since").and_then(Value::as_str);
    screen.wake();
    screen.may(None)?;
    let display = pick(screen, params)?;
    // Password apps are blacked out of every picture that is not the owner's own.
    let owner = owners(params);
    let before = match owner {
        true => Vec::new(),
        false => screen.windows()?,
    };
    if live::asked(params) {
        let whole = match private::any(&before) {
            true => None,
            false => screen.encoded(&display, max_width, quality, None),
        };
        let image = match whole {
            Some(shot) => decoded(&shot?)?,
            None => picture::shrink_again(capture(screen, &display, owner, &before)?, max_width),
        };
        let mut out = live::answer(image, quality, since)?;
        out["display"] = json!(display.index);
        return Ok(out);
    }
    let whole = match private::any(&before) {
        true => None,
        false => screen.encoded(&display, max_width, quality, since),
    };
    let shot = match whole {
        Some(shot) => shot?,
        None => picture::picture(
            capture(screen, &display, owner, &before)?,
            max_width,
            quality,
            since,
        )?,
    };
    Ok(answer(display.index, shot))
}

/// Whether this request is the owner's own: only the web routes say so.
fn owners(params: &Value) -> bool {
    params.get("owner").and_then(Value::as_bool) == Some(true)
}

/// A picture of the display, with what `before` listed blacked out, and what is there now too: a
/// window can open or close while the picture is taken.
fn capture(
    screen: &mut dyn Screen,
    display: &Display,
    owner: bool,
    before: &[private::Window],
) -> Result<image::RgbImage, Fail> {
    let mut image = screen.capture(display)?;
    if !owner {
        private::blank(&mut image, display, before);
        private::blank(&mut image, display, &screen.windows()?);
    }
    Ok(image)
}

/// The pixels of a picture a screen encoded itself, to compare with the last one.
fn decoded(shot: &picture::Picture) -> Result<image::RgbImage, Fail> {
    let bad = || {
        (
            "capture_failed",
            "the picture could not be read".to_string(),
        )
    };
    let jpeg = shot
        .jpeg_b64
        .as_deref()
        .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok())
        .ok_or_else(bad)?;
    image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg)
        .map(|i| i.into_rgb8())
        .map_err(|_| bad())
}

/// What is on the display by name.
fn ui(screen: &mut dyn Screen, params: &Value) -> Result<Value, Fail> {
    screen.wake();
    screen.may(None)?;
    let display = pick(screen, params)?;
    if !owners(params) {
        private::may_type(&screen.windows()?)?;
    }
    let (all, from_picture) = named(screen, &display, owners(params))?;
    listed(screen, params, &display, &display, all, from_picture)
}

/// What one app shows by name.
fn app_ui(screen: &mut dyn Screen, params: &Value, only: &Only) -> Result<Value, Fail> {
    screen.wake();
    screen.may(None)?;
    let view = only.view(screen, params)?;
    let (all, from_picture) = only.named(screen, &view)?;
    let mut out = listed(screen, params, &view.area, &view.whole, all, from_picture)?;
    out["app"] = json!(only.name());
    Ok(out)
}

/// The list a caller gets, cut to what is under a place when one is asked about.
fn listed(
    screen: &mut dyn Screen,
    params: &Value,
    display: &Display,
    whole: &Display,
    mut all: Vec<Element>,
    from_picture: bool,
) -> Result<Value, Fail> {
    // Only what is under a place, when one is asked about: what a click there would press.
    let place = params.get("at").and_then(|at| {
        let part = |k: &str| at.get(k).and_then(Value::as_f64);
        Some(Place {
            x: part("x")?,
            y: part("y")?,
        })
    });
    if let Some(place) = place {
        let at = point(display, place);
        // Words read off a picture are smaller than the button around them.
        all.retain(|e| {
            let slack = if from_picture { e.height / 2 } else { 2 };
            e.under(at, slack, whole)
        });
    }
    let (rows, more) = elements::list(&all, display);
    let mut out = json!({ "display": display.index, "elements": rows, "more": more });
    if let Some(app) = screen.front_app() {
        out["app"] = json!(app);
    }
    if place.is_none()
        && let Some(other) = elements::mostly_on(&all, whole, &screen.displays()?)
    {
        out["elsewhere"] = json!(other);
    }
    if place.is_some() {
        out["at"] = json!(true);
    }
    if from_picture {
        out["from_picture"] = json!(true);
    }
    Ok(out)
}

/// What is on the display by name, and whether it was read off a picture of it: the words, where
/// the screen cannot say what is what.
fn named(
    screen: &mut dyn Screen,
    display: &Display,
    owner: bool,
) -> Result<(Vec<Element>, bool), Fail> {
    let cannot = match screen.elements(display) {
        Ok(all) => {
            // The window list already kept HQ out of a password app in front. The app that was
            // read is checked too, in case the two disagree.
            if let Some(app) = screen.front_app()
                && !owner
                && private::is_private(app)
            {
                return Err(private::kept_out(app));
            }
            return Ok((all, false));
        }
        Err(fail) if fail.0 == "unsupported" => fail,
        Err(fail) => return Err(fail),
    };
    // Password apps are black in it before it is read.
    let before = screen.windows()?;
    let picture = capture(screen, display, owner, &before)?;
    let Some(read) = screen.read_picture(&picture) else {
        return Err(cannot);
    };
    let (tsv, scale) = read?;
    Ok((
        ocr::elements(&tsv, scale, display, picture.dimensions()),
        true,
    ))
}

pub(crate) fn point(display: &Display, at: Place) -> (i32, i32) {
    let along = |from: i32, size: u32, part: f64| {
        from + (part * f64::from(size.saturating_sub(1))).round() as i32
    };
    (
        along(display.x, display.width, at.x),
        along(display.y, display.height, at.y),
    )
}

fn act(screen: &mut dyn Screen, params: &Value, only: Option<&Only>) -> Result<Value, Fail> {
    let actions = action::parse(params)?;
    let phone_key = |a: &Action| matches!(a, Action::Key { key, .. } if key.is_phone_only());
    if screen.platform() != "android" && actions.iter().any(phone_key) {
        return Err(("invalid", "that key is only on a phone".into()));
    }
    let missing = screen.missing();
    if missing.contains(&"accessibility") {
        return Err((
            "accessibility_permission",
            permissions::refused(&missing, "control"),
        ));
    }
    screen.wake();
    // Only a call marked as the owner's own is not watched: a caller that forgets is. Nothing of
    // the owner's own is limited to an app.
    let owner = only.is_none() && owners(params);
    let watch = screen.watch().filter(|_| !owner);
    let watching = || watch.map(|w| w.lock().unwrap_or_else(|e| e.into_inner()));
    let view: Option<(&Only, View)> = match only {
        Some(only) => {
            // Before anything is brought to the front: the person there may be using it.
            if let (Some(mut watch), Some(at)) = (watching(), screen.pointer_at()) {
                watch.check(at, Instant::now())?;
            }
            screen.may(None)?;
            Some((only, only.ready(screen, params, &actions)?))
        }
        None => None,
    };
    let display = match &view {
        Some((_, view)) => view.area.clone(),
        None => pick(screen, params)?,
    };
    // Where HQ believes the pointer is, after its own steps.
    let mut pointer = screen.pointer_at();
    for (done, action) in actions.iter().enumerate() {
        let stopped = match (watching(), screen.pointer_at()) {
            (Some(mut watch), Some(at)) => watch.check(at, Instant::now()),
            _ => Ok(()),
        };
        let mut held = Held::default();
        let result = stopped
            .and_then(|()| screen.may(Some(action)))
            .and_then(|()| match owner {
                true => Ok(()),
                false => keep_out(screen, &display, action),
            })
            .and_then(|()| match &view {
                Some((only, view)) => only.may(screen, view, action),
                None => Ok(()),
            })
            .and_then(|()| perform(screen, &display, action, &mut held, owner, view.as_ref()));
        // Always, also after a failure: nothing HQ pressed stays down.
        let released = held.release(screen);
        if let Ok(moved) = &result {
            pointer = moved.or(pointer);
            if let (Some(mut watch), Some(at)) = (watching(), pointer) {
                watch.left(at, Instant::now());
            }
        }
        if let Err((code, message)) = result.map(drop).and(released) {
            return Err((
                code,
                format!("{message} ({done} of {} actions were done)", actions.len()),
            ));
        }
        screen.pause(30);
    }
    Ok(json!({ "done": actions.len() }))
}

/// Refuses a step that would reach a password app's window.
fn keep_out(screen: &mut dyn Screen, display: &Display, action: &Action) -> Result<(), Fail> {
    let windows = screen.windows()?;
    if !private::any(&windows) {
        return Ok(());
    }
    let at = |place: Place| private::may_point(&windows, point(display, place));
    match action {
        Action::Move { .. } => Ok(()),
        Action::Click { at: place, .. } | Action::Scroll { at: place, .. } => at(*place),
        Action::Drag { from, to, .. } => at(*from).and_then(|()| at(*to)),
        // The keys that leave it, or close its popup.
        Action::Key { key, mods } if leaves(*key, mods) => Ok(()),
        Action::Type { .. } | Action::Key { .. } | Action::Press { .. } | Action::Fill { .. } => {
            private::may_type(&windows)
        }
    }
}

/// Switching to another app, hiding or minimising this one, or Escape.
fn leaves(key: Key, mods: &[Modifier]) -> bool {
    let with = |m: Modifier| mods.contains(&m);
    match key {
        Key::Escape => mods.is_empty(),
        Key::Tab => with(Modifier::Cmd) || with(Modifier::Alt),
        Key::Char('h' | 'm') => mods == [Modifier::Cmd],
        _ => false,
    }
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
    owner: bool,
    view: Option<&(&Only, View)>,
) -> Result<Option<(i32, i32)>, Fail> {
    match action {
        Action::Move { at } => {
            let at = point(display, *at);
            screen.pointer(at, None)?;
            Ok(Some(at))
        }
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
                click(screen, at, *button, n, held)?;
            }
            Ok(Some(at))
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
            Ok(Some(to))
        }
        Action::Scroll { at, dx, dy } => {
            let at = point(display, *at);
            screen.pointer(at, None)?;
            screen.scroll(at, *dx, *dy)?;
            Ok(Some(at))
        }
        Action::Type { text } => {
            type_text(screen, text, held)?;
            Ok(None)
        }
        Action::Key { key, mods } => {
            held.hold(screen, mods)?;
            press_key(screen, *key, held)?;
            Ok(None)
        }
        Action::Press { what } => {
            let (index, element, from_picture) = locate(screen, display, what, false, owner, view)?;
            if !from_picture && screen.press(index, &element)? {
                return Ok(None);
            }
            let at = element.middle();
            if let Some((only, _)) = view {
                only.reaches(screen, at)?;
            }
            screen.pointer(at, None)?;
            click(screen, at, Button::Left, 1, held)?;
            Ok(Some(at))
        }
        Action::Fill { what, text } => {
            let (index, element, from_picture) = locate(screen, display, what, true, owner, view)?;
            // Words off a picture are not fields: typing over one would replace who knows what.
            if from_picture {
                return Err((
                    "unsupported",
                    "HQ reads this screen from its picture, so it cannot fill a field by name: \
                     click into the field and type"
                        .into(),
                ));
            }
            if screen.fill(index, &element, text)? {
                return Ok(None);
            }
            // No way to set it: into the field, everything selected, and typed over.
            let at = element.middle();
            if let Some((only, _)) = view {
                only.reaches(screen, at)?;
            }
            screen.pointer(at, None)?;
            click(screen, at, Button::Left, 1, held)?;
            let all = if screen.platform() == "macos" {
                Modifier::Cmd
            } else {
                Modifier::Ctrl
            };
            held.hold(screen, &[all])?;
            press_key(screen, Key::Char('a'), held)?;
            held.release(screen)?;
            match text.is_empty() {
                true => press_key(screen, Key::Backspace, held)?,
                false => type_text(screen, text, held)?,
            }
            Ok(Some(at))
        }
    }
}

/// The element a step means, waiting a moment for one that is on its way.
fn locate(
    screen: &mut dyn Screen,
    display: &Display,
    what: &Named,
    filling: bool,
    owner: bool,
    view: Option<&(&Only, View)>,
) -> Result<(usize, Element, bool), Fail> {
    let started = Instant::now();
    let mut tries = 0;
    loop {
        tries += 1;
        let last = tries >= APPEARS_TRIES || started.elapsed() >= APPEARS;
        let found = match view {
            Some((only, view)) => only.named(screen, view),
            None => named(screen, display, owner),
        };
        match found {
            Ok((mut all, from_picture))
                if last || elements::ready(&all, display, what, filling) =>
            {
                return match elements::find(&all, display, what, filling) {
                    Ok(at) => Ok((at, all.swap_remove(at), from_picture)),
                    Err((code, message)) => {
                        let displays = screen.displays()?;
                        let other = elements::elsewhere(&all, display, &displays, &what.name);
                        Err(match other {
                            Some(n) => (
                                code,
                                format!("{message} It is on display {n}: pass display {n}."),
                            ),
                            None => (code, message),
                        })
                    }
                };
            }
            Ok(_) => {}
            // Between two windows, or too busy to answer: once more.
            Err(fail) if fail.0 == "screen_failed" && !last => {}
            Err(fail) => return Err(fail),
        }
        screen.pause(APPEARS_PAUSE_MS);
        // The person may have taken over, or a password window come up, while HQ waited.
        if !owner {
            if let (Some(watch), Some(at)) = (screen.watch(), screen.pointer_at()) {
                let mut watch = watch.lock().unwrap_or_else(|e| e.into_inner());
                watch.check(at, Instant::now())?;
            }
            private::may_type(&screen.windows()?)?;
        }
    }
}

fn click(
    screen: &mut dyn Screen,
    at: (i32, i32),
    button: Button,
    count: u8,
    held: &mut Held,
) -> Result<(), Fail> {
    held.button = Some((at, button, count));
    screen.button(at, button, true, count)?;
    screen.pause(20);
    screen.button(at, button, false, count)?;
    held.button = None;
    screen.pause(40);
    Ok(())
}

/// Text as keys: a newline is Return and a tab is Tab.
fn type_text(screen: &mut dyn Screen, text: &str, held: &mut Held) -> Result<(), Fail> {
    let mut rest = text;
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

/// A computer with no screen to drive: `open` always fails on it, so nothing here ever runs.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) enum Unsupported {}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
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
