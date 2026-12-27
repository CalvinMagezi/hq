//! The rules rows of the Memory card: standing rules HQ suggested from what the owner typed
//! (`hq_memory::rules`), each with a choice of Not yet, Keep or Drop.
//!
//! A tap on Keep is the owner's approval and the only way a rule goes live: it writes the kept
//! rules into the pinned note `_system/STANDING_RULES.md` as the owner's own write, so HQ's
//! pinned-note rules (`docs/PINNED_NOTES.md`) trust it. A rule that is only suggested is read by
//! nobody, not by HQ and not by any model.

use hq_core::settings_cards::{Choice, Control, Row};
use hq_db::standing_rules::{self as store, Rule, Status};
use hq_memory::rules::{MAX_KEPT, NOTE_PATH, render_note};
use serde_json::{Value, json};

use crate::WsState;

/// A row key is this and the rule's id.
pub(super) const PREFIX: &str = "rule:";
/// Suggestions shown at once; more wait their turn.
const MAX_SHOWN_SUGGESTED: usize = 5;
/// A dropped rule stays on the card this long, so its Undo still has a row to act on.
const DROPPED_SHOWN_SECS: i64 = 24 * 3600;

fn options() -> Control {
    let choice = |value: &str, label: &str| Choice {
        value: value.into(),
        label: label.into(),
    };
    Control::Choice {
        options: vec![
            choice("suggested", "Not yet"),
            choice("kept", "Keep"),
            choice("dropped", "Drop"),
        ],
    }
}

fn value_of(status: Status) -> &'static str {
    match status {
        Status::Kept => "kept",
        Status::Dropped => "dropped",
        Status::Candidate | Status::Suggested => "suggested",
    }
}

fn detail(rule: &Rule) -> String {
    match rule.status {
        Status::Kept => match rule.repeats {
            0 => "In use in every chat.".into(),
            1 => "In use. You said it again once since.".into(),
            n => format!("In use. You said it again {n} times since, so the wording may be off."),
        },
        Status::Dropped => "Dropped. HQ will not suggest it again.".into(),
        Status::Candidate | Status::Suggested => {
            "HQ noticed this in what you typed. It does not use it until you keep it.".into()
        }
    }
}

/// The rows: kept rules, then suggestions, then a rule dropped in the last day.
pub(super) fn rows(state: &WsState) -> Vec<Row> {
    let now = chrono::Utc::now().timestamp();
    let all = state.db.with_conn(store::all).unwrap_or_default();
    let mut shown_suggested = 0;
    all.into_iter()
        .filter(|r| match r.status {
            Status::Kept => true,
            Status::Suggested => {
                shown_suggested += 1;
                shown_suggested <= MAX_SHOWN_SUGGESTED
            }
            Status::Dropped => r.decided_at.is_some_and(|at| now - at < DROPPED_SHOWN_SECS),
            Status::Candidate => false,
        })
        .map(|r| Row {
            key: format!("{PREFIX}{}", r.id),
            label: r.text.clone(),
            detail: Some(detail(&r)),
            control: options(),
            value: json!(value_of(r.status)),
        })
        .collect()
}

/// A line for the card when a kept rule is not in what HQ reads: the note's pin was taken off, or
/// is no longer the owner's. Other pins cannot crowd it out.
pub(super) fn unread_note(state: &WsState) -> Option<String> {
    let kept = state
        .db
        .with_conn(store::all)
        .ok()?
        .iter()
        .any(|r| r.status == Status::Kept);
    if !kept {
        return None;
    }
    let reads = crate::vault_api::hq_reads(&state.vault_path, false, &state.db);
    (!reads.iter().any(|(path, _)| path == NOTE_PATH)).then(|| {
        "HQ is not reading your rules note, because its pin was taken off or is not yours. Pin it again to let it in.".to_string()
    })
}

/// Writes the kept rules into the pinned note as the owner's own write, and indexes it.
fn write_note(state: &WsState) -> Result<(), String> {
    let mut kept: Vec<Rule> = state
        .db
        .with_conn(store::all)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|r| r.status == Status::Kept)
        .collect();
    kept.sort_by_key(|r| (r.kept_at, r.first_seen));
    let refs: Vec<&Rule> = kept.iter().collect();
    let abs = state.vault_path.join(NOTE_PATH);
    let _held = hq_vault::note_lock::lock_note(NOTE_PATH);
    if kept.is_empty() && !abs.exists() {
        return Ok(());
    }
    let raw = render_note(&refs);
    if let Some(dir) = abs.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    hq_core::fs_atomic::write_atomic(&abs, raw.as_bytes())
        .map_err(|e| format!("could not write the rules note: {e}"))?;
    crate::vault_api::index_web_note(state, &abs, &raw);
    crate::vault_api::record_owner_write(state, &abs);
    Ok(())
}

/// One tap on a rule row.
pub(super) fn write(state: &WsState, key: &str, value: &Value) -> Result<(), String> {
    let id = key.strip_prefix(PREFIX).ok_or("that is not a rule")?;
    let wanted = match value.as_str() {
        Some("kept") => Status::Kept,
        Some("dropped") => Status::Dropped,
        Some("suggested") => Status::Suggested,
        _ => return Err("that is not a choice for a rule".into()),
    };
    let now = chrono::Utc::now().timestamp();
    let rule = state
        .db
        .with_conn(|c| store::get(c, id))
        .map_err(|e| e.to_string())?
        .ok_or("that rule is gone")?;
    if wanted == Status::Kept {
        let kept = state
            .db
            .with_conn(store::all)
            .map_err(|e| e.to_string())?
            .iter()
            .filter(|r| r.status == Status::Kept)
            .count();
        if kept >= MAX_KEPT {
            return Err(format!(
                "{MAX_KEPT} rules are kept, which is the most. Drop one first."
            ));
        }
    }
    state
        .db
        .with_conn(|c| store::set_status(c, id, wanted, now))
        .map_err(|e| e.to_string())?;
    // Only keeping or taking back a kept rule changes what HQ reads.
    if (wanted == Status::Kept || rule.status == Status::Kept)
        && let Err(e) = write_note(state)
    {
        let _ = state
            .db
            .with_conn(|c| store::set_status(c, id, rule.status, now));
        return Err(e);
    }
    Ok(())
}
