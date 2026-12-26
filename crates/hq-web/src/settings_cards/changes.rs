//! The "did this replace that?" rows of the Memory card: a new note that may have changed an older
//! one (`hq_memory::same_fact`). Both notes stay in use until the owner answers. Replace old marks
//! the older one out of date, and Not yet takes that back.

use hq_core::settings_cards::{Choice, Control, Row};
use hq_db::memory_changes::{self, Answer, Change};
use serde_json::{Value, json};

use crate::WsState;

/// A row key is this, the new memory's id, a colon and the older one's.
pub(super) const PREFIX: &str = "change:";
/// Questions shown at once; more wait their turn.
const MAX_SHOWN: i64 = 3;

fn options() -> Control {
    let choice = |answer: Answer, label: &str| Choice {
        value: answer.as_str().into(),
        label: label.into(),
    };
    Control::Choice {
        options: vec![
            choice(Answer::Asked, "Not yet"),
            choice(Answer::Replaced, "Replace old"),
            choice(Answer::KeptBoth, "Keep both"),
        ],
    }
}

fn detail(change: &Change) -> String {
    match change.status {
        Answer::Asked => format!(
            "Newer note. Does it replace this older one? \"{}\"",
            change.old
        ),
        Answer::Replaced => format!("Out of date now, and kept: \"{}\"", change.old),
        Answer::KeptBoth => format!("Both kept. The older one: \"{}\"", change.old),
    }
}

pub(super) fn rows(state: &WsState) -> Vec<Row> {
    let now = chrono::Utc::now().timestamp();
    state
        .db
        .with_conn(|c| memory_changes::recent(c, now, MAX_SHOWN))
        .unwrap_or_default()
        .into_iter()
        .map(|change| Row {
            key: format!("{PREFIX}{}:{}", change.new_id, change.old_id),
            label: change.new.clone(),
            detail: Some(detail(&change)),
            control: options(),
            value: json!(change.status.as_str()),
        })
        .collect()
}

/// One tap on a question row.
pub(super) fn write(state: &WsState, key: &str, value: &Value) -> Result<(), String> {
    let (new_id, old_id) = key
        .strip_prefix(PREFIX)
        .and_then(|ids| ids.split_once(':'))
        .and_then(|(new, old)| Some((new.parse().ok()?, old.parse().ok()?)))
        .ok_or("that is not a question about a note")?;
    let answer = value
        .as_str()
        .and_then(Answer::parse)
        .ok_or("that is not a choice for this note")?;
    let found = state
        .db
        .with_conn(|c| memory_changes::answer(c, new_id, old_id, answer))
        .map_err(|e| e.to_string())?;
    if found {
        Ok(())
    } else {
        Err("that note is gone".into())
    }
}
