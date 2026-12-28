//! What HQ or an agent is doing on a screen right now, so the owner can watch it and stop it from
//! any page. Each look, read and step is noted here as it starts, and the pages are told that
//! something changed; they ask [`watching`] for what. Nothing is written down, and what was typed
//! is never kept.

use std::sync::{LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

/// A screen nothing has been done to for this long is no longer in use. A model can think for a
/// good while between two steps.
const QUIET: Duration = Duration::from_secs(90);
/// Longest name from the screen shown in a step.
const NAME_CHARS: usize = 40;

/// One screen in use, as the pages show it.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Watched {
    /// The computer, or the computer and the phone on it: what the Screen page is opened on.
    pub id: String,
    pub host: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone: Option<String>,
    /// "HQ", or the name of the outside agent.
    pub who: String,
    pub step: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// Where the last click landed, as fractions of the picture.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub click: Option<(f64, f64)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<u64>,
    /// Counts the steps noted, so a page can tell a new one from one it has.
    pub seq: u64,
    /// How long until this counts as over if nothing else happens.
    pub quiet_in_ms: u64,
}

struct Seen {
    /// The actor, or empty for HQ's own chat.
    holder: String,
    at: Instant,
    shown: Watched,
}

static SEEN: Mutex<(u64, Vec<Seen>)> = Mutex::new((0, Vec::new()));

type ChangeHook = Box<dyn Fn() + Send + Sync>;
static HOOKS: LazyLock<RwLock<Vec<ChangeHook>>> = LazyLock::new(Default::default);

fn seen() -> std::sync::MutexGuard<'static, (u64, Vec<Seen>)> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Run `hook` whenever what is being done on a screen changes, so an open page can ask again.
pub fn on_change(hook: impl Fn() + Send + Sync + 'static) {
    HOOKS
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .push(Box::new(hook));
}

fn changed() {
    for hook in HOOKS.read().unwrap_or_else(|e| e.into_inner()).iter() {
        hook();
    }
}

/// Notes what `holder` is about to do on the screen `id`.
pub(super) fn note(holder: &str, who: &str, id: &str, args: &Value) {
    {
        let mut seen = seen();
        seen.0 += 1;
        let seq = seen.0;
        let list = &mut seen.1;
        list.retain(|s| s.at.elapsed() < QUIET);
        let old = list
            .iter()
            .position(|s| s.holder == holder && s.shown.id == id)
            .map(|i| list.remove(i).shown);
        let step = words(args);
        let (host, phone) = match id.split_once('/') {
            Some((host, phone)) => (host.to_string(), Some(phone.to_string())),
            None => (id.to_string(), None),
        };
        // The same words again (a second look) keep the line before them.
        let before = old.as_ref().and_then(|o| {
            if o.step == step {
                o.before.clone()
            } else {
                Some(o.step.clone())
            }
        });
        // A look after a click keeps the ring where it was.
        let click = click_of(args).or_else(|| old.as_ref().and_then(|o| o.click));
        let display = args
            .get("display")
            .and_then(Value::as_u64)
            .or_else(|| old.as_ref().and_then(|o| o.display));
        list.push(Seen {
            holder: holder.to_string(),
            at: Instant::now(),
            shown: Watched {
                id: id.to_string(),
                host,
                phone,
                who: who.to_string(),
                step,
                before,
                click,
                display,
                seq,
                quiet_in_ms: 0,
            },
        });
    }
    changed();
}

/// The screens in use, the latest first.
pub fn watching() -> Vec<Watched> {
    let seen = seen();
    let mut out: Vec<Watched> = seen
        .1
        .iter()
        .filter_map(|s| {
            let left = QUIET.checked_sub(s.at.elapsed())?;
            let mut shown = s.shown.clone();
            shown.quiet_in_ms = left.as_millis() as u64;
            Some(shown)
        })
        .collect();
    out.sort_by_key(|w| std::cmp::Reverse(w.seq));
    out
}

/// Whether anything was done on this computer or a phone on it a moment ago.
pub(super) fn in_use(host: &str) -> bool {
    seen()
        .1
        .iter()
        .any(|s| s.shown.host == host && s.at.elapsed() < QUIET)
}

/// Forgets what was noted and `gone` picks, and tells the pages if that was anything.
pub(super) fn forget(gone: impl Fn(&str, &Watched) -> bool) {
    let dropped = {
        let mut seen = seen();
        let had = seen.1.len();
        seen.1.retain(|s| !gone(&s.holder, &s.shown));
        had != seen.1.len()
    };
    if dropped {
        changed();
    }
}

/// What a call does, in words for the owner. A list of steps is told by its first.
fn words(args: &Value) -> String {
    match super::action_of(args).as_str() {
        "look" => return "Looking at the screen".into(),
        "read" => return "Reading the screen".into(),
        "unlock" => return "Unlocking the phone".into(),
        _ => {}
    }
    let steps: Vec<&Value> = super::steps_of(args).collect();
    let Some(first) = steps.first() else {
        return "Using the screen".into();
    };
    let name = || short(first["name"].as_str().unwrap_or_default());
    let mut said = match first["type"].as_str().unwrap_or_default() {
        "press" => format!("Pressing {}", name()),
        "fill" => format!("Writing in {}", name()),
        "click" => "Clicking".into(),
        "drag" => "Dragging".into(),
        "scroll" => "Scrolling".into(),
        "wait" if first["name"].is_string() => format!("Waiting for {}", name()),
        "wait" => "Waiting".into(),
        // What is typed stays out: it can be a password.
        "type" => "Typing".into(),
        "key" => format!(
            "Pressing the {} key",
            short(first["key"].as_str().unwrap_or_default())
        ),
        _ => "Using the screen".into(),
    };
    match steps.len() - 1 {
        0 => {}
        1 => said.push_str(" and 1 more step"),
        more => said.push_str(&format!(" and {more} more steps")),
    }
    said
}

fn short(name: &str) -> String {
    let one: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
    match one.char_indices().nth(NAME_CHARS) {
        Some((at, _)) => format!("{}…", &one[..at]),
        None => one,
    }
}

/// Where the last click or drag of a call ends, when it was given as a place.
fn click_of(args: &Value) -> Option<(f64, f64)> {
    super::steps_of(args)
        .filter_map(|step| {
            let (x, y) = match step["type"].as_str()? {
                "click" => ("x", "y"),
                "drag" => ("to_x", "to_y"),
                _ => return None,
            };
            Some((step[x].as_f64()?, step[y].as_f64()?))
        })
        .last()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_step_is_told_in_words_and_what_was_typed_stays_out() {
        let act = json!({"action": "act", "actions": [
            {"type": "type", "text": "hunter2"},
            {"type": "click", "x": 0.25, "y": 0.5},
            {"type": "key", "key": "return"},
        ]});
        assert_eq!(words(&act), "Typing and 2 more steps");
        assert_eq!(click_of(&act), Some((0.25, 0.5)));
        let press = json!({"action": "act", "actions": [{"type": "press", "name": "A\n  very long name of a button that goes on and on and on"}]});
        assert_eq!(
            words(&press),
            "Pressing A very long name of a button that goes o…"
        );
        assert_eq!(click_of(&press), None);
    }

    #[test]
    fn a_screen_in_use_keeps_the_step_before_and_the_ring() {
        let _turn = crate::computer_screen::my_turn();
        let click = json!({"action": "act", "actions": [{"type": "click", "x": 0.1, "y": 0.2}]});
        note("", "HQ", "watched-desk", &click);
        note("", "HQ", "watched-desk", &json!({"action": "look"}));
        note("", "HQ", "watched-desk", &json!({"action": "look"}));
        let now = watching();
        let desk = now.iter().find(|w| w.id == "watched-desk").unwrap();
        assert_eq!(desk.step, "Looking at the screen");
        assert_eq!(desk.before.as_deref(), Some("Clicking"));
        assert_eq!(desk.click, Some((0.1, 0.2)));
        assert!(desk.quiet_in_ms > 80_000);
        assert!(in_use("watched-desk"));

        note("", "HQ", "watched-desk/R1", &json!({"action": "read"}));
        forget(|_, w| w.host == "watched-desk");
        assert!(!in_use("watched-desk"));
        assert!(watching().iter().all(|w| w.host != "watched-desk"));
    }
}
