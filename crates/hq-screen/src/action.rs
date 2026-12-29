//! What a caller can ask the screen to do, checked in full before anything is touched.

use serde::Deserialize;
use serde_json::Value;

use crate::{Fail, Named};

/// Most actions one call carries.
pub(crate) const MAX_ACTIONS: usize = 32;
/// Most characters one call types, over all its actions.
pub(crate) const MAX_TEXT_CHARS: usize = 4000;
/// Most lines one scroll moves.
const MAX_SCROLL: i32 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Button {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Modifier {
    /// Command on a Mac, the Super key elsewhere.
    Cmd,
    Ctrl,
    /// Option on a Mac.
    Alt,
    Shift,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Return,
    Tab,
    Escape,
    Backspace,
    Delete,
    Space,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// A phone's own keys.
    Back,
    HomeScreen,
    Recents,
    Wake,
    /// Turns the screen off; the phone locks as its own setting says.
    Lock,
    /// F1 to F12.
    Function(u8),
    Char(char),
}

impl Key {
    pub(crate) fn is_phone_only(self) -> bool {
        matches!(
            self,
            Key::Back | Key::HomeScreen | Key::Recents | Key::Wake | Key::Lock
        )
    }

    fn parse(name: &str) -> Option<Key> {
        let mut chars = name.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            return (!c.is_control()).then_some(Key::Char(c.to_ascii_lowercase()));
        }
        let lower = name.to_ascii_lowercase();
        Some(match lower.as_str() {
            "return" | "enter" => Key::Return,
            "tab" => Key::Tab,
            "escape" | "esc" => Key::Escape,
            "backspace" => Key::Backspace,
            "delete" => Key::Delete,
            "space" => Key::Space,
            "up" => Key::Up,
            "down" => Key::Down,
            "left" => Key::Left,
            "right" => Key::Right,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            "back" => Key::Back,
            "homescreen" => Key::HomeScreen,
            "recents" => Key::Recents,
            "wake" => Key::Wake,
            "lock" => Key::Lock,
            f => {
                let n: u8 = f.strip_prefix('f')?.parse().ok()?;
                (1..=12).contains(&n).then_some(Key::Function(n))?
            }
        })
    }
}

/// A place on the picture: fractions of its width and height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Move {
        at: Place,
    },
    Click {
        at: Place,
        button: Button,
        /// Which click of a double or triple click the first one is: 2 for the second tap of
        /// two quick ones sent as separate calls.
        first: u8,
        count: u8,
        mods: Vec<Modifier>,
    },
    Drag {
        from: Place,
        to: Place,
        button: Button,
    },
    Scroll {
        at: Place,
        dx: i32,
        dy: i32,
    },
    Type {
        text: String,
    },
    Key {
        key: Key,
        mods: Vec<Modifier>,
    },
    /// Press the thing called that, wherever it is.
    Press {
        what: Named,
    },
    /// Replace what a field called that holds.
    Fill {
        what: Named,
        text: String,
    },
}

#[derive(Deserialize)]
struct Raw {
    #[serde(rename = "type")]
    kind: String,
    x: Option<f64>,
    y: Option<f64>,
    to_x: Option<f64>,
    to_y: Option<f64>,
    #[serde(default)]
    dx: i32,
    #[serde(default)]
    dy: i32,
    #[serde(default)]
    button: Button,
    count: Option<u8>,
    first: Option<u8>,
    #[serde(default)]
    mods: Vec<Modifier>,
    text: Option<String>,
    key: Option<String>,
    name: Option<String>,
    role: Option<String>,
    nth: Option<usize>,
}

fn bad(message: impl Into<String>) -> Fail {
    ("invalid", message.into())
}

fn place(x: Option<f64>, y: Option<f64>) -> Result<Place, Fail> {
    let within = |v: f64| v.is_finite() && (0.0..=1.0).contains(&v);
    match (x, y) {
        (Some(x), Some(y)) if within(x) && within(y) => Ok(Place { x, y }),
        _ => Err(bad("x and y must both be between 0 and 1")),
    }
}

/// Text to put somewhere, counted against the call's limit.
fn words(text: Option<String>, kind: &str, typed: &mut usize) -> Result<String, Fail> {
    let text = text.ok_or_else(|| bad(format!("{kind} needs text")))?;
    *typed += text.chars().count();
    if *typed > MAX_TEXT_CHARS {
        return Err(bad(format!(
            "at most {MAX_TEXT_CHARS} characters in one call"
        )));
    }
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
    {
        return Err(bad("text cannot hold control characters"));
    }
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

fn named(
    name: Option<String>,
    role: Option<String>,
    nth: Option<usize>,
    kind: &str,
) -> Result<Named, Fail> {
    let name = name
        .filter(|n| !n.trim().is_empty())
        .ok_or_else(|| bad(format!("{kind} needs the name of the thing")))?;
    Ok(Named {
        name,
        role: role.filter(|r| !r.is_empty()),
        nth,
    })
}

/// Reads and checks the `actions` of a `screen.act` call. One bad action refuses them all.
pub(crate) fn parse(params: &Value) -> Result<Vec<Action>, Fail> {
    let list = params
        .get("actions")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(|| bad("actions must be a list with at least one action"))?;
    if list.len() > MAX_ACTIONS {
        return Err(bad(format!("at most {MAX_ACTIONS} actions in one call")));
    }
    let mut typed = 0usize;
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        let raw: Raw = serde_json::from_value(item.clone())
            .map_err(|e| bad(format!("an action is not readable: {e}")))?;
        let mut mods = raw.mods;
        mods.dedup();
        out.push(match raw.kind.as_str() {
            "move" => Action::Move {
                at: place(raw.x, raw.y)?,
            },
            "click" => Action::Click {
                at: place(raw.x, raw.y)?,
                button: raw.button,
                first: raw.first.unwrap_or(1).clamp(1, 3),
                count: raw.count.unwrap_or(1).clamp(1, 3),
                mods,
            },
            "drag" => Action::Drag {
                from: place(raw.x, raw.y)?,
                to: place(raw.to_x, raw.to_y)?,
                button: raw.button,
            },
            "scroll" => Action::Scroll {
                at: place(raw.x, raw.y)?,
                dx: raw.dx.clamp(-MAX_SCROLL, MAX_SCROLL),
                dy: raw.dy.clamp(-MAX_SCROLL, MAX_SCROLL),
            },
            "type" => Action::Type {
                text: words(raw.text.filter(|t| !t.is_empty()), "type", &mut typed)?,
            },
            "press" => Action::Press {
                what: named(raw.name, raw.role, raw.nth, "press")?,
            },
            "fill" => Action::Fill {
                what: named(raw.name, raw.role, raw.nth, "fill")?,
                text: words(raw.text, "fill", &mut typed)?,
            },
            "key" => Action::Key {
                key: raw
                    .key
                    .as_deref()
                    .and_then(Key::parse)
                    .ok_or_else(|| bad("key needs the name of a key"))?,
                mods,
            },
            other => return Err(bad(format!("there is no action called {other:?}"))),
        });
    }
    Ok(out)
}
