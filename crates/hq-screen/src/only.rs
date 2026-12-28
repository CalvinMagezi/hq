//! One app instead of the whole screen. `screen.app_look`, `screen.app_ui` and `screen.app_act`
//! answer for the windows of the app named in `app` and nothing else, so a caller that needs a
//! browser never sees the mail beside it, the notes on the desktop or a passing notification.
//! The picture is cut to what the app shows, the rest of it is black, and places are fractions of
//! that picture. A click has to land on the app and typing has to go to it.
//!
//! What it keeps out is the picture and the names. It does not sandbox the app: what the app
//! itself shows (its other tabs, a file dialog it opens) is the app's.
//!
//! Methods of their own, so a host too old to know them refuses instead of showing everything.

use image::imageops::{self, FilterType};
use image::{Rgb, RgbImage};
use serde_json::Value;

use crate::action::Place;
use crate::private::{self, Window};
use crate::run::{displays, point};
use crate::{Action, Display, Element, Fail, Key, Modifier, Screen, ocr};

const MAX_NAME: usize = 60;
/// A window this big on each side is one a person works in.
const MAIN: u32 = 100;
/// The least a menu or a popup measures. A menu bar icon is less.
const POPUP: u32 = 40;
/// Programs that draw a part of another app's window: the Mac's Open and Save sheets.
const HELPERS: &[&str] = &["openandsavepanelservice"];
/// Launchers and system prompts, which take the keyboard without being ordinary windows.
const PROMPTS: &[&str] = &[
    "spotlight",
    "securityagent",
    "usernotificationcenter",
    "raycast",
    "alfred",
];
/// How often, and how long apart, an app that was just opened or raised is looked for.
const TRIES: u32 = 10;
const WAIT_MS: u64 = 300;

/// An app's name as it is compared: letters and digits, without case.
fn plain(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn refused(message: String) -> Fail {
    ("only_app", message)
}

/// The app a call is limited to.
pub(crate) struct Only {
    name: String,
    key: String,
}

/// What shows of that app on one display.
pub(crate) struct View {
    /// The part of the display its windows cover, used in place of the display: places are
    /// fractions of it.
    pub area: Display,
    /// The whole of that display: how big a button looks is judged against it, not the cut.
    pub whole: Display,
    /// The windows in the picture, front to back.
    windows: Vec<Window>,
    /// The one a person would say they are in.
    main: Window,
}

fn holds(w: &Window, (x, y): (i32, i32)) -> bool {
    let (x, y) = (i64::from(x), i64::from(y));
    x >= i64::from(w.x)
        && y >= i64::from(w.y)
        && x < i64::from(w.x) + i64::from(w.width)
        && y < i64::from(w.y) + i64::from(w.height)
}

fn middle(w: &Window) -> (i32, i32) {
    (
        w.x.saturating_add((w.width / 2) as i32),
        w.y.saturating_add((w.height / 2) as i32),
    )
}

/// Left, top, right, bottom.
type Edges = (i64, i64, i64, i64);

fn edges(x: i32, y: i32, width: u32, height: u32) -> Edges {
    let (x, y) = (i64::from(x), i64::from(y));
    (x, y, x + i64::from(width), y + i64::from(height))
}

fn overlap(a: Edges, b: Edges) -> Edges {
    (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3))
}

fn is_empty(e: Edges) -> bool {
    e.2 <= e.0 || e.3 <= e.1
}

fn on(w: &Window, display: &Display) -> bool {
    let shown = edges(display.x, display.y, display.width, display.height);
    !is_empty(overlap(edges(w.x, w.y, w.width, w.height), shown))
}

/// Whether the app's name is one of `names`.
fn called(w: &Window, names: &[&str]) -> bool {
    names.contains(&plain(&w.app).as_str())
}

impl Only {
    pub(crate) fn of(params: &Value) -> Result<Self, Fail> {
        let name = params["app"].as_str().map(str::trim).unwrap_or_default();
        let key = plain(name);
        // It can end up as an argument to the system's "open this app", so a path is not a name.
        if key.is_empty()
            || name.chars().count() > MAX_NAME
            || name.starts_with('-')
            || name.contains(['/', '\\'])
            || name.chars().any(char::is_control)
        {
            return Err((
                "invalid",
                "app must be an app's name, as its window or menu writes it".into(),
            ));
        }
        if private::is_private(name) {
            return Err((
                "private_app",
                format!("HQ is kept out of {name}: it holds passwords or codes."),
            ));
        }
        Ok(Self {
            name: name.to_string(),
            key,
        })
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    fn owns(&self, w: &Window) -> bool {
        plain(&w.app) == self.key
    }

    /// The app's own window, or one a system program draws for it.
    fn part(&self, w: &Window) -> bool {
        self.owns(w) || called(w, HELPERS)
    }

    fn not_there(&self, windows: &[Window]) -> Fail {
        let mut there: Vec<&str> = windows
            .iter()
            .filter(|w| w.solid && !w.app.is_empty() && !private::is_private(&w.app))
            .map(|w| w.app.as_str())
            .collect();
        there.sort_unstable();
        there.dedup();
        there.truncate(20);
        let others = match there.is_empty() {
            true => String::new(),
            false => format!(" Apps with a window there: {}.", there.join(", ")),
        };
        (
            "app_not_there",
            format!("{} has no window on that screen.{others}", self.name),
        )
    }

    /// The app's front window, what it has open over it (menus, dialogs, sheets), and the window
    /// behind a dialog. Its other windows stay out.
    pub(crate) fn view(&self, screen: &mut dyn Screen, params: &Value) -> Result<View, Fail> {
        let mut all = displays(screen)?;
        let windows = screen.windows()?;
        let asked = params.get("display").and_then(Value::as_u64);
        if let Some(asked) = asked {
            all.retain(|d| d.index as u64 == asked);
            if all.is_empty() {
                return Err(("invalid", format!("that computer has no display {asked}")));
            }
        }
        let there = |w: &Window| self.owns(w) && all.iter().any(|d| on(w, d));
        let big = |w: &Window| w.width >= MAIN && w.height >= MAIN;
        let at = windows
            .iter()
            .position(|w| there(w) && w.solid && big(w))
            .or_else(|| windows.iter().position(|w| there(w) && big(w)))
            .ok_or_else(|| self.not_there(&windows))?;
        let main = windows[at].clone();
        let display = all
            .iter()
            .find(|d| holds(&edges_window(d), middle(&main)))
            .or_else(|| all.iter().find(|d| on(&main, d)))
            .cloned()
            .ok_or_else(|| self.not_there(&windows))?;
        let mut shown = Vec::new();
        for (i, w) in windows.iter().enumerate() {
            let take = match i.cmp(&at) {
                // In front of it: menus and popups, not a menu bar icon.
                std::cmp::Ordering::Less => self.part(w) && w.width >= POPUP && w.height >= POPUP,
                std::cmp::Ordering::Equal => true,
                // Behind it: the window a dialog belongs to, and a sheet's other half.
                std::cmp::Ordering::Greater => {
                    self.part(w)
                        && holds(w, middle(&main))
                        && u64::from(w.width) * u64::from(w.height)
                            > u64::from(main.width) * u64::from(main.height) * 3 / 2
                }
            };
            if take && on(w, &display) {
                shown.push(w.clone());
            }
        }
        let around = shown
            .iter()
            .map(|w| edges(w.x, w.y, w.width, w.height))
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
            .unwrap_or_default();
        let cut = overlap(
            around,
            edges(display.x, display.y, display.width, display.height),
        );
        if is_empty(cut) {
            return Err(self.not_there(&windows));
        }
        let area = Display {
            index: display.index,
            x: cut.0 as i32,
            y: cut.1 as i32,
            width: (cut.2 - cut.0) as u32,
            height: (cut.3 - cut.1) as u32,
            main: display.main,
        };
        Ok(View {
            area,
            whole: display,
            windows: shown,
            main,
        })
    }

    /// A picture of what shows of the app. Where the computer can picture one window at a time
    /// (a Mac), nothing else can be in it. Elsewhere the screen is pictured and everything that
    /// is not the app's is blacked out.
    pub(crate) fn picture(&self, screen: &mut dyn Screen, view: &View) -> Result<RgbImage, Fail> {
        if let Some(first) = screen.capture_window(&view.main) {
            return compose(screen, view, first?);
        }
        let before = screen.windows()?;
        let mut picture = screen.capture(&view.area)?;
        self.mask(&mut picture, view, &before);
        // A window can open or close while the picture is taken.
        self.mask(&mut picture, view, &screen.windows()?);
        Ok(picture)
    }

    fn mask(&self, picture: &mut RgbImage, view: &View, windows: &[Window]) {
        private::paint(picture, &view.area, windows, true, |w| {
            if view.windows.iter().any(|v| v.id == w.id) && self.part(w) {
                Some(false)
            } else {
                (w.covers || private::is_private(&w.app)).then_some(true)
            }
        });
    }

    /// Whether a click at `at` reaches this app.
    fn under(&self, windows: &[Window], at: (i32, i32)) -> Result<(), Fail> {
        let takes = |w: &&Window| {
            (self.part(w) || w.covers || called(w, PROMPTS) || private::is_private(&w.app))
                && holds(w, at)
        };
        match windows.iter().find(takes) {
            Some(w) if self.part(w) => Ok(()),
            Some(w) => Err(refused(format!(
                "you are limited to {}, and {} is at that place.",
                self.name, w.app
            ))),
            None => Err(refused(format!(
                "you are limited to {}, and that place is not on it.",
                self.name
            ))),
        }
    }

    /// Refuses a click at `at` that would land elsewhere: a window can open over the app while a
    /// step waits for what it names.
    pub(crate) fn reaches(&self, screen: &mut dyn Screen, at: (i32, i32)) -> Result<(), Fail> {
        self.under(&screen.windows()?, at)
    }

    /// Whether what is typed would go to this app.
    fn in_front(&self, windows: &[Window]) -> Result<(), Fail> {
        let prompt = windows
            .iter()
            .find(|w| called(w, PROMPTS) && w.width >= MAIN && w.height >= POPUP);
        let front = prompt
            .or_else(|| windows.iter().find(|w| w.focused))
            .or_else(|| windows.iter().find(|w| w.solid));
        match front {
            Some(w) if self.part(w) => Ok(()),
            Some(w) => Err(refused(format!(
                "you are limited to {}, and {} has the keyboard.",
                self.name, w.app
            ))),
            None => Err(refused(format!("{} is not in front.", self.name))),
        }
    }

    /// The windows of other apps that are over part of the app's front one.
    fn over(&self, windows: &[Window], view: &View) -> Vec<u64> {
        let main = &view.main;
        let under = edges(main.x, main.y, main.width, main.height);
        windows
            .iter()
            .take_while(|w| w.id != main.id)
            .filter(|w| w.covers && !self.part(w))
            .filter(|w| !is_empty(overlap(edges(w.x, w.y, w.width, w.height), under)))
            .map(|w| w.id)
            .collect()
    }

    /// Refuses a step that would reach, or go to, anything but this app.
    pub(crate) fn may(
        &self,
        screen: &mut dyn Screen,
        view: &View,
        action: &Action,
    ) -> Result<(), Fail> {
        if let Action::Key { key, mods } = action
            && leaves(screen.platform(), *key, mods)
        {
            return Err(refused(format!(
                "that shortcut leaves {}, which you are limited to.",
                self.name
            )));
        }
        let windows = screen.windows()?;
        let at = |place: Place| self.under(&windows, point(&view.area, place));
        match action {
            Action::Move { .. } => Ok(()),
            Action::Click { at: place, .. } | Action::Scroll { at: place, .. } => at(*place),
            Action::Drag { from, to, .. } => at(*from).and_then(|()| at(*to)),
            Action::Type { .. }
            | Action::Key { .. }
            | Action::Press { .. }
            | Action::Fill { .. } => self.in_front(&windows),
        }
    }

    /// Gets the app in front before steps run in it, opening it when it has no window. It does
    /// nothing else in that case where the caller cannot have seen what it is about to click.
    pub(crate) fn ready(
        &self,
        screen: &mut dyn Screen,
        params: &Value,
        actions: &[Action],
    ) -> Result<View, Fail> {
        let view = match self.view(screen, params) {
            Ok(view) => view,
            Err(gone) if gone.0 == "app_not_there" => {
                if screen.bring(&self.name, None).is_err() {
                    return Err(gone);
                }
                for _ in 0..TRIES {
                    screen.pause(WAIT_MS);
                    if self.view(screen, params).is_ok() {
                        return Err(refused(format!(
                            "{} had no window, so HQ opened it and did nothing else. Look at it, then carry on.",
                            self.name
                        )));
                    }
                }
                return Err(gone);
            }
            Err(other) => return Err(other),
        };
        let windows = screen.windows()?;
        let over = self.over(&windows, &view);
        if over.is_empty() && self.in_front(&windows).is_ok() {
            return Ok(view);
        }
        let brought = screen.bring(&self.name, Some(&view.main));
        // It already has the keyboard: what is partly over it only closes those places to clicks.
        if self.in_front(&windows).is_err() {
            brought?;
        }
        let mut front = self.in_front(&screen.windows()?);
        for _ in 0..TRIES {
            if front.is_ok() {
                break;
            }
            screen.pause(WAIT_MS);
            front = self.in_front(&screen.windows()?);
        }
        front?;
        let uncovered = self.over(&screen.windows()?, &view).len() < over.len();
        let points = |a: &Action| {
            matches!(
                a,
                Action::Click { .. } | Action::Drag { .. } | Action::Scroll { .. }
            )
        };
        // Where windows are cut from the screen, what was behind another could not be seen.
        if uncovered && screen.capture_window(&view.main).is_none() && actions.iter().any(points) {
            return Err(refused(format!(
                "{} was behind other windows, so HQ brought it to the front and did nothing else. Look at it, then send the steps again.",
                self.name
            )));
        }
        self.view(screen, params)
    }

    /// What the app shows by name, and whether it was read off its picture. What is not in view
    /// keeps its place in the list, with no size, so the screen's numbering still holds.
    pub(crate) fn named(
        &self,
        screen: &mut dyn Screen,
        view: &View,
    ) -> Result<(Vec<Element>, bool), Fail> {
        // Asked of the app itself where that can be done: nothing else is in the answer.
        if let Some(all) = screen.app_elements(view.main.pid) {
            return Ok((all?, false));
        }
        let cannot = match screen.elements(&view.area) {
            Ok(mut all) => {
                let windows = screen.windows()?;
                for element in &mut all {
                    if self.under(&windows, element.middle()).is_err() {
                        element.width = 0;
                        element.name.clear();
                        element.value.clear();
                    }
                }
                return Ok((all, false));
            }
            Err(fail) if fail.0 == "unsupported" => fail,
            Err(fail) => return Err(fail),
        };
        let picture = self.picture(screen, view)?;
        let Some(read) = screen.read_picture(&picture) else {
            return Err(cannot);
        };
        let (tsv, scale) = read?;
        let found = ocr::elements(&tsv, scale, &view.area, picture.dimensions());
        Ok((found, true))
    }
}

/// A display's own rectangle, to ask whether a point is on it.
fn edges_window(d: &Display) -> Window {
    Window {
        x: d.x,
        y: d.y,
        width: d.width,
        height: d.height,
        ..Window::default()
    }
}

/// The windows' own pictures, back to front, each where it stands on a black ground.
fn compose(screen: &mut dyn Screen, view: &View, main: RgbImage) -> Result<RgbImage, Fail> {
    let (area, front) = (&view.area, &view.main);
    // A sharp screen has more dots in a picture than it has points.
    let scale = f64::from(main.width()) / f64::from(front.width.max(1));
    let dots = |v: f64| (v * scale).round();
    let size = |v: u32| dots(f64::from(v)).clamp(1.0, 16_384.0) as u32;
    let mut out = RgbImage::from_pixel(size(area.width), size(area.height), Rgb([0, 0, 0]));
    for window in view.windows.iter().rev() {
        let shot = match window.id == front.id {
            true => main.clone(),
            // One that closed meanwhile is simply not there.
            false => match screen.capture_window(window) {
                Some(Ok(shot)) => shot,
                _ => continue,
            },
        };
        let (width, height) = (size(window.width), size(window.height));
        let shot = match shot.dimensions() == (width, height) {
            true => shot,
            false => imageops::resize(&shot, width, height, FilterType::Triangle),
        };
        let x = dots(f64::from(window.x) - f64::from(area.x)) as i64;
        let y = dots(f64::from(window.y) - f64::from(area.y)) as i64;
        imageops::replace(&mut out, &shot, x, y);
    }
    Ok(out)
}

/// Shortcuts that switch app, open a launcher or reach the system.
fn leaves(platform: &str, key: Key, mods: &[Modifier]) -> bool {
    let with = |m: Modifier| mods.contains(&m);
    if platform == "macos" {
        let arrow = matches!(key, Key::Up | Key::Down | Key::Left | Key::Right);
        (with(Modifier::Cmd) && matches!(key, Key::Tab | Key::Space))
            || (with(Modifier::Ctrl) && (arrow || key == Key::Space))
            || (with(Modifier::Cmd) && with(Modifier::Alt) && key == Key::Escape)
    } else {
        // `cmd` is the Windows or Super key there, and all of it belongs to the system.
        with(Modifier::Cmd)
            || (with(Modifier::Alt) && matches!(key, Key::Tab | Key::Escape))
            || (with(Modifier::Ctrl) && (with(Modifier::Alt) || key == Key::Escape))
    }
}
