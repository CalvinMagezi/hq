//! The daemon's pass over the watches, the phone's reports, and the one way a watch speaks.
//!
//! What the owner is told is built from the watch's own title and counts alone: no line of a page,
//! mail or message ever reaches the chat or a push.

use anyhow::Result;
use hq_core::types::{ValueItem, ValueKind, WATCHER_SOURCE};
use hq_core::watch::Spec;
use hq_db::Database;
use hq_db::watches::{self, Watch};
use serde_json::{Value, json};

use super::look::{Senses, State, look};

/// The kind of the chat line about a watch.
pub const NOTICE_KIND: &str = "watcher";
/// Looks in one pass, so one slow site cannot hold up everything else for long.
const LOOKS_PER_PASS: usize = 12;
/// Looks failing for this long are worth one line.
const UNREADABLE_AFTER_SECS: i64 = 24 * 60 * 60;
/// Ended watches are kept this long for `list`, then deleted.
pub const KEEP_ENDED_SECS: i64 = 14 * 24 * 60 * 60;
/// Least time between two firings of one phone watch, and the most in a day.
const PHONE_GAP_SECS: i64 = 60;
const PHONE_PER_DAY: u64 = 40;

/// What one pass did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    pub looked: usize,
    pub fired: usize,
    pub ended: usize,
}

/// Says it once: an inbox item (which pushes, unless the phone already rang) and one line in the
/// chat that asked (a topic's, else main). Both are keyed, so saying it again after a crash adds nothing.
fn announce(db: &Database, w: &Watch, key: &str, line: &str, push: bool) -> Result<()> {
    if push {
        let item = ValueItem::new(
            WATCHER_SOURCE,
            ValueKind::Fyi,
            w.title.clone(),
            line.to_string(),
        )
        .with_dedup_key(key.to_string());
        hq_db::value_items::emit(db, &item)?;
    }
    db.with_conn(|c| {
        let thread = hq_db::topics::chat::report_thread(c, w.owner_thread.as_deref())?;
        if !hq_db::chat::notice_exists(c, &thread, NOTICE_KIND, key)? {
            let notice = json!({ "kind": NOTICE_KIND, "subject": key, "watch": w.short_ref() });
            hq_db::chat::add_notice(c, &thread, line, &notice)?;
        }
        Ok(())
    })
}

/// What the watch waited for happened.
fn fire(db: &Database, w: &Watch, what: &str, push: bool, now: i64) -> Result<()> {
    let key = format!("watch-{}-fired-{}", w.id, w.fired_count);
    let line = format!("{}: {what}.", w.title);
    watches::add_event(
        db,
        &w.id,
        now,
        watches::EVENT_FIRED,
        &key,
        &line,
        w.then_prompt.is_some(),
    )?;
    announce(db, w, &key, &line, push)?;
    watches::mark_fired(db, &w.id, now)?;
    if !w.repeats {
        watches::end(db, &w.id, watches::DONE, now)?;
    }
    Ok(())
}

/// A line about a watch that did not fire: its deadline, its end, or that it cannot be checked.
fn say(db: &Database, w: &Watch, kind: &str, line: &str, now: i64) -> Result<()> {
    let key = format!("watch-{}-{kind}", w.id);
    watches::add_event(db, &w.id, now, kind, &key, line, false)?;
    announce(db, w, &key, line, true)
}

/// Deadlines and time limits, for every open watch including the phone's. True when it ended.
fn keep_time(db: &Database, w: &Watch, now: i64) -> Result<bool> {
    if now >= w.expires_at {
        if watches::end(db, &w.id, watches::EXPIRED, now)? {
            let days = ((w.expires_at - w.created_at) / 86_400).max(1);
            let tail = if w.fired_count == 0 {
                " It had not happened."
            } else {
                ""
            };
            let line = format!(
                "{}: I stopped watching after {days} day{}.{tail} Ask me to watch again if you still want it.",
                w.title,
                if days == 1 { "" } else { "s" }
            );
            say(db, w, watches::EVENT_EXPIRED, &line, now)?;
        }
        return Ok(true);
    }
    if w.deadline_at.is_some_and(|d| now >= d) {
        if w.fired_count == 0 {
            let line = if w.status == watches::WAITING_PHONE {
                format!(
                    "{}: the time you gave has come, and this watch was never turned on on your phone, so I could not see it.",
                    w.title
                )
            } else {
                format!(
                    "{}: it has not happened by the time you gave. I am still watching.",
                    w.title
                )
            };
            say(db, w, watches::EVENT_DEADLINE, &line, now)?;
        }
        watches::clear_deadline(db, &w.id)?;
    }
    Ok(false)
}

/// Looks at every watch that is due, says what happened, ends what is over. One small query when
/// nothing is being watched. Blocking: call it from a blocking thread.
pub fn sweep(db: &Database, senses: &Senses, now: i64) -> Result<Swept> {
    let mut swept = Swept::default();
    let mut open = watches::open(db)?;
    open.sort_by_key(|w| w.next_check_at);
    for w in open {
        if keep_time(db, &w, now)? {
            swept.ended += 1;
            continue;
        }
        if w.status != watches::WATCHING || w.next_check_at > now || swept.looked >= LOOKS_PER_PASS
        {
            continue;
        }
        let Ok(spec) = serde_json::from_str::<Spec>(&w.spec) else {
            watches::end(db, &w.id, watches::CANCELLED, now)?;
            continue;
        };
        if spec.on_phone() {
            continue;
        }
        // Stopped while earlier looks ran.
        if !watches::get(db, &w.id)?.is_some_and(|w| w.is_open()) {
            continue;
        }
        swept.looked += 1;
        let mut state = State::parse(&w.state);
        match look(&spec, &mut state, senses) {
            Ok(seen) => {
                // A look can take a minute: a watch stopped meanwhile says nothing.
                let Some(current) = watches::get(db, &w.id)?.filter(Watch::is_open) else {
                    continue;
                };
                if let Some(what) = &seen.fired {
                    fire(db, &current, what, true, now)?;
                    swept.fired += 1;
                }
                let next = now + seen.again_in.unwrap_or(w.every_secs).min(w.every_secs);
                watches::record_look(db, &w.id, &state.to_json(), next)?;
            }
            Err(e) => {
                let since =
                    watches::record_failure(db, &w.id, &e, now + w.every_secs.max(300), now)?;
                if now - since >= UNREADABLE_AFTER_SECS && !w.failure_told {
                    let line = format!(
                        "{}: I have not been able to check this for a day. I keep trying; ask me to list your watches to see why.",
                        w.title
                    );
                    let key = format!("watch-{}-unreadable-{since}", w.id);
                    watches::add_event(
                        db,
                        &w.id,
                        now,
                        watches::EVENT_UNREADABLE,
                        &key,
                        &line,
                        false,
                    )?;
                    announce(db, &w, &key, &line, true)?;
                    watches::mark_failure_told(db, &w.id)?;
                }
            }
        }
    }
    watches::prune(db, now - KEEP_ENDED_SECS)?;
    Ok(swept)
}

/// The phone says one of its watches matched. Only the fact comes here: the phone shows the
/// message itself. False when the watch is not one the phone may fire now.
pub fn phone_fired(db: &Database, id: &str, now: i64) -> Result<bool> {
    let Some(w) = watches::get(db, id)?.filter(|w| w.status == watches::WATCHING) else {
        return Ok(false);
    };
    let on_phone = serde_json::from_str::<Spec>(&w.spec).is_ok_and(|s| s.on_phone());
    if !on_phone || w.last_fired_at.is_some_and(|t| now - t < PHONE_GAP_SECS) {
        return Ok(false);
    }
    let today = now / 86_400;
    let kept: Value = serde_json::from_str(&w.state).unwrap_or_default();
    let count = if kept["day"].as_i64() == Some(today) {
        kept["n"].as_u64().unwrap_or(0)
    } else {
        0
    };
    if count >= PHONE_PER_DAY {
        return Ok(false);
    }
    watches::record_look(
        db,
        id,
        &json!({"day": today, "n": count + 1}).to_string(),
        now,
    )?;
    // The phone already rang, with the words only it has.
    fire(db, &w, "your phone saw it", false, now)?;
    Ok(true)
}

/// What a watch asks HQ to do when it fires: the prompt of the turn. Nothing from outside is in
/// it, only the owner's words and the watch's own.
pub fn then_prompt(w: &Watch) -> Option<String> {
    let task = w.then_prompt.as_deref()?;
    let spec: Spec = serde_json::from_str(&w.spec).ok()?;
    let kept = if spec.on_phone() {
        " The message itself stays on the owner's phone: you do not have it and must not guess it."
    } else {
        ""
    };
    Some(format!(
        "A watch the owner set up has fired: \"{}\" (you were waiting until {}).{kept}\n\nWhat the owner asked for when it fires:\n{task}",
        w.title,
        spec.describe()
    ))
}
