//! One approval, one answer about every place it can be answered from.
//!
//! An approval used to be judged again on each screen that showed it: the phone's notification shade, the
//! lock screen, the watch, the home screen, the desktop bar and the in-app card each had their own rule, and
//! they disagreed (the home screen allowed a delete the shade would only open). Now HQ decides once, from the
//! facts it already holds (tier, what the call loses, outside text, whether the card says everything, how old
//! the ask is), and sends the result as `reach` on the item. Every screen draws its buttons from `reach` and
//! nothing else. An answer that names where it came from (`from`) is checked again here against the item as
//! it stands now, so a stale notice or an edited app cannot allow what HQ would not have offered. Declining is
//! never held back.
//!
//! A request that has no tool row can still be judged when the code that raised it wrote its own one
//! line of the whole of it (`hq_db::approval_requests::PlainLine`), as the Lockbox does.
//!
//! `reach` is absent for what is not a plain approval (a helper's question, a sandbox grant, a sign-in, a
//! pairing): those keep the rules of the screen that shows them.

use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};

use crate::error::ApiError;
use crate::lock_guard::FROM_LOCK;
use crate::notice_words::LOCK_ALLOW_MAX_AGE_SECS;
use crate::notifications_api::{NotificationItem, NotificationState, scan_value_rows};

/// The source of an approval a claude.ai connection raised (`oauth::guard`): no tool row, the whole
/// request in its text.
const CONNECTOR_SOURCE: &str = "mcp-connector";

/// Arguments longer than this are read with the card open before Allow is offered.
const LONG_REQUEST_CHARS: usize = 3000;

/// Keys of an item's metadata that carry its own plain line, and that a yes may be given away from the
/// card. Set from the stored row only.
pub(crate) const PLAIN_LINE: &str = "notice_line";
pub(crate) const MAY_ALLOW: &str = "notice_may_allow";

/// A place an approval can be answered from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Surface {
    /// The card in HQ's own app, or its banner on other screens.
    App,
    /// The launcher's Approvals card on an unlocked phone.
    Home,
    /// The phone's notification shade, unlocked, with the owner's details switch on.
    Shade,
    /// The desktop's summoned bar.
    Bar,
    /// A notice on the computer's own notification centre: general words only.
    Desktop,
    /// A locked phone's notice: general words only.
    Lock,
    /// A watch.
    Wrist,
}

impl Surface {
    const ALL: [Surface; 7] = [
        Surface::App,
        Surface::Home,
        Surface::Shade,
        Surface::Bar,
        Surface::Desktop,
        Surface::Lock,
        Surface::Wrist,
    ];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Surface::App => "app",
            Surface::Home => "home",
            Surface::Shade => "shade",
            Surface::Bar => "bar",
            Surface::Desktop => "desktop",
            Surface::Lock => FROM_LOCK,
            Surface::Wrist => "wrist",
        }
    }

    /// The `from` an answer carries, or `None` for a word HQ does not know. `app` is not a source:
    /// an answer from HQ's own app carries none.
    pub(crate) fn from_wire(from: &str) -> Option<Surface> {
        Surface::ALL
            .into_iter()
            .find(|s| *s != Surface::App && s.key() == from)
    }

    /// How many characters of the request's plain line the place has room for. A place of general
    /// words has none, so it can only allow what HQ calls low risk.
    fn room(self) -> Option<usize> {
        match self {
            Surface::App => None,
            Surface::Home | Surface::Bar => Some(300),
            Surface::Shade => Some(400),
            Surface::Desktop | Surface::Lock | Surface::Wrist => Some(0),
        }
    }

    fn general_words(self) -> bool {
        matches!(self, Surface::Desktop | Surface::Lock | Surface::Wrist)
    }
}

/// What a place may offer for an approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reach {
    /// Decline and Allow once.
    Allow,
    /// Decline, and Open for the rest.
    Decline,
    /// Open only.
    Open,
}

impl Reach {
    fn word(self) -> &'static str {
        match self {
            Reach::Allow => "allow",
            Reach::Decline => "decline",
            Reach::Open => "open",
        }
    }
}

/// The facts the rule reads, taken from the item and never from words a model wrote.
struct Facts {
    tier: String,
    read_first: bool,
    tainted: bool,
    loses: bool,
    /// HQ's own plain line of the whole request, when there is one.
    line: Option<String>,
    /// False for a yes that lasts or cannot be undone: it is given with the card open.
    away_ok: bool,
    lock_ok: bool,
    wrist_ok: bool,
    age_secs: i64,
}

fn is_connector(item: &NotificationItem) -> bool {
    item.metadata.extra.get("source_task").map(String::as_str) == Some(CONNECTOR_SOURCE)
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The arguments of a connection's request, from its fixed wording, as one compact line, and any plain
/// note HQ added after them. `None` when the text is not in the shape HQ wrote it, so nothing is guessed.
fn connector_line(item: &NotificationItem) -> Option<String> {
    let after = item
        .description
        .split_once(hq_tools::approval_note::ARGS_LEAD)?
        .1;
    let (args_text, rest) = after.split_once("\n\n")?;
    // A long email may be asked for, and it is read with the card open.
    if args_text.chars().count() > LONG_REQUEST_CHARS {
        return None;
    }
    let args: Value = serde_json::from_str(args_text).ok()?;
    let note = collapse(hq_tools::approval_note::before_closing(rest)?);
    let head = collapse(&item.title);
    let mut line = format!("{head} {args}");
    if !note.is_empty() {
        line.push(' ');
        line.push_str(&note);
    }
    Some(line)
}

/// One plain line for a tool approval: the label and its facts, when the facts are the whole of it.
fn tool_line(item: &NotificationItem, approval: &Value) -> Option<String> {
    if !approval
        .get("summary_complete")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return None;
    }
    let summary = approval.get("summary")?.as_array()?;
    let rows = |aids: bool| -> Vec<String> {
        summary
            .iter()
            .filter(|r| aids || r.get("aid").and_then(Value::as_bool) != Some(true))
            .filter_map(|r| {
                let label = r.get("label")?.as_str()?;
                let value = r.get("value")?.as_str()?;
                Some(collapse(&format!("{label}: {value}")))
            })
            .collect()
    };
    let label = item
        .notice_words
        .as_ref()
        .and_then(|n| n.get("label"))
        .and_then(Value::as_str)
        .unwrap_or("A tool call");
    let line =
        |rows: Vec<String>| (!rows.is_empty()).then(|| format!("{label}. {}", rows.join(" · ")));
    // A row that only explains must not make a request too long to answer from the shade or the
    // home screen: there the facts alone are the line.
    let fits = |l: &String| {
        Surface::Home
            .room()
            .is_some_and(|room| l.chars().count() <= room)
    };
    line(rows(true)).filter(fits).or_else(|| line(rows(false)))
}

fn facts_of(item: &NotificationItem, now: DateTime<Utc>) -> Option<Facts> {
    if item.state != NotificationState::Pending
        || item.metadata.dialog.is_some()
        || item.metadata.sign_in.is_some()
        || item.metadata.ask.is_some()
        || !(item.actions.iter().any(|a| a == "approve")
            && item.actions.iter().any(|a| a == "reject"))
    {
        return None;
    }
    let age_secs = (now - item.created_at).num_seconds();
    let flag = |a: &Value, k: &str| a.get(k).and_then(Value::as_bool).unwrap_or(false);
    if let Some(a) = item.metadata.approval.as_ref() {
        let words = item.notice_words.as_ref();
        return Some(Facts {
            tier: words
                .and_then(|n| n.get("tier"))
                .and_then(Value::as_str)
                .unwrap_or("R2")
                .to_string(),
            read_first: a.get("read_first").is_some_and(|v| !v.is_null()),
            tainted: flag(a, "tainted"),
            loses: flag(a, "loses"),
            line: tool_line(item, a),
            away_ok: true,
            lock_ok: words
                .and_then(|n| n.get("lock"))
                .and_then(|l| l.get("allow"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            wrist_ok: words
                .and_then(|n| n.get("wrist"))
                .and_then(|w| w.get("approve"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            age_secs,
        });
    }
    if is_connector(item) {
        // A request from outside carries no tool row: it is R2 whatever it is, and it is read in full
        // or not at all.
        let line = connector_line(item);
        return Some(Facts {
            tier: "R2".into(),
            read_first: line.is_none(),
            tainted: false,
            loses: false,
            line,
            away_ok: true,
            lock_ok: false,
            wrist_ok: false,
            age_secs,
        });
    }
    if let Some(line) = item.metadata.extra.get(PLAIN_LINE) {
        // It names logins and keys: never from a locked phone, a watch or a general notice.
        return Some(Facts {
            tier: "R2".into(),
            read_first: false,
            tainted: false,
            loses: false,
            line: Some(line.clone()),
            away_ok: item.metadata.extra.contains_key(MAY_ALLOW),
            lock_ok: false,
            wrist_ok: false,
            age_secs,
        });
    }
    None
}

fn young(age_secs: i64) -> bool {
    (-60..=LOCK_ALLOW_MAX_AGE_SECS).contains(&age_secs)
}

fn rule(surface: Surface, f: &Facts) -> Reach {
    match surface {
        Surface::Lock => {
            if f.lock_ok && !f.read_first && !f.loses && !f.tainted && young(f.age_secs) {
                Reach::Allow
            } else {
                Reach::Open
            }
        }
        // A wrist always may decline. It allows only what HQ calls low risk, and young.
        Surface::Wrist => {
            if f.wrist_ok && !f.read_first && !f.loses && young(f.age_secs) {
                Reach::Allow
            } else {
                Reach::Decline
            }
        }
        // A computer's own notice carries general words, so it follows the lock screen's rule, minus the
        // age (a desk is not a pocket).
        Surface::Desktop => {
            if f.lock_ok && !f.read_first && !f.loses && !f.tainted {
                Reach::Allow
            } else {
                Reach::Open
            }
        }
        Surface::App => {
            if f.read_first {
                Reach::Decline
            } else {
                Reach::Allow
            }
        }
        Surface::Home | Surface::Shade | Surface::Bar => {
            // A change to HQ's own reach is decided in a place with room to read it.
            if f.tier == "R3" {
                return Reach::Open;
            }
            let whole = match (&f.line, surface.room()) {
                (Some(line), Some(room)) => line.chars().count() <= room,
                _ => false,
            };
            if f.read_first || !whole || !f.away_ok {
                Reach::Decline
            } else {
                Reach::Allow
            }
        }
    }
}

/// What `surface` may offer for `item` at `now`, or `None` for an item that is not a plain approval.
pub(crate) fn reach_of(
    item: &NotificationItem,
    surface: Surface,
    now: DateTime<Utc>,
) -> Option<Reach> {
    facts_of(item, now).map(|f| rule(surface, &f))
}

/// The `reach` object of a waiting approval: one answer per place, and the one plain line the places with
/// room draw. `None` for anything that is not a plain approval.
pub(crate) fn reach_json(item: &NotificationItem, now: DateTime<Utc>) -> Option<Value> {
    let f = facts_of(item, now)?;
    let mut places = Map::new();
    for s in Surface::ALL {
        places.insert(s.key().to_string(), json!(rule(s, &f).word()));
    }
    let mut out = json!({ "places": places });
    if let Some(line) = f.line.as_ref().filter(|l| l.chars().count() <= 400) {
        out["line"] = json!(line);
    }
    Some(out)
}

/// Checks an answer that names where it came from. Declining always passes. An allow passes only when
/// `surface` may offer Allow for the item as it stands now. An item that is not a plain approval keeps the
/// rule of the screen that showed it.
pub(crate) fn guard(
    db: &hq_db::Database,
    val_id: &str,
    action: &str,
    surface: Surface,
) -> Result<(), ApiError> {
    if action != "approve" {
        return Ok(());
    }
    let id = format!("val_{val_id}");
    let rows = scan_value_rows(db, Some("pending")).map_err(ApiError::internal)?;
    match rows.iter().find(|n| n.id == id) {
        Some(item) => match reach_of(item, surface, Utc::now()) {
            Some(Reach::Allow) | None => Ok(()),
            Some(_) => Err(refused(surface)),
        },
        None => Ok(()),
    }
}

fn refused(surface: Surface) -> ApiError {
    ApiError::Forbidden(
        if surface.general_words() {
            "this one needs a look at the screen: open HQ to allow it"
        } else {
            "this one needs a closer look: open HQ to allow it"
        }
        .to_string(),
    )
}

#[cfg(test)]
mod tests;
