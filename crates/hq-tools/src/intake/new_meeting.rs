//! "New meeting": the owner's own note, filled in from the calendar event they are in.
//!
//! The note is for typing. [`super::router`] never writes meeting notes into it: a notes document
//! of the same meeting is filed beside it.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use hq_core::intake::{MEETINGS_FOLDER, finance, normalise_title};
use hq_core::types::Note;
use hq_db::calendar::{self, Event};
use hq_db::{Database, owner_prefs};
use hq_vault::VaultClient;
use serde_json::{Value, json};

use super::calendar::day_start;
use super::router::file_name;
use crate::provenance::{Recorder, Writer};

/// Who started the note. A note that says this is the owner's to type in.
pub(super) const STARTED_BY: &str = "started_by";
pub(super) const BY_OWNER: &str = "owner";

/// How long before a meeting starts its note can already be opened.
const EARLY_MINUTES: i64 = 15;

const BODY: &str = "## Agenda\n\n\n## Notes\n\n\n## Decisions\n\n\n## Actions\n\n";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMeeting {
    pub path: String,
    /// False when the note was already there.
    pub created: bool,
    /// The title and names came from a calendar event, so from outside HQ.
    pub from_event: bool,
}

fn local(db: &Database, at: DateTime<Utc>) -> (NaiveDate, String) {
    match owner_prefs::timezone(db) {
        Some(tz) => {
            let at = at.with_timezone(&tz);
            (at.date_naive(), at.format("%H.%M").to_string())
        }
        None => {
            let at = at.with_timezone(&chrono::Local);
            (at.date_naive(), at.format("%H.%M").to_string())
        }
    }
}

/// The timed event the owner is in, or about to be in. Of several, the one that started last.
fn current_event(db: &Database, now: DateTime<Utc>) -> Result<Option<Event>> {
    let soon = (now + Duration::minutes(EARLY_MINUTES)).timestamp();
    let from = day_start(db, local(db, now).0 - Duration::days(1)).timestamp();
    let events = db.with_conn(|c| calendar::between(c, from, soon + 1))?;
    Ok(events
        .into_iter()
        .filter(|e| !e.all_day && e.starts_at <= soon && e.ends_at > now.timestamp())
        .max_by_key(|e| e.starts_at))
}

/// Makes the note of the meeting on now, or returns the one already there.
pub fn new_meeting(
    db: &Arc<Database>,
    vault: &VaultClient,
    now: DateTime<Utc>,
) -> Result<NewMeeting> {
    let (today, clock) = local(db, now);
    let event = current_event(db, now)?;
    let title = match &event {
        Some(e) if !normalise_title(&e.title).is_empty() => e.title.clone(),
        _ => format!("Meeting {clock}"),
    };
    // The meeting's own day, which is yesterday for one that runs past midnight.
    let date = event
        .as_ref()
        .and_then(|e| DateTime::from_timestamp(e.starts_at, 0))
        .map_or(today, |at| local(db, at).0);
    // A money meeting's note is kept where the other money notes are.
    let folder = if finance::is_finance(&[title.as_str()]) {
        super::meetings::MONEY_FOLDER
    } else {
        MEETINGS_FOLDER
    };

    let prefix = format!("{date} - ");
    let wanted = normalise_title(&file_name(&title));
    let existing = vault.list_notes_recursive(folder)?.into_iter().find(|p| {
        std::path::Path::new(p)
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|stem| stem.strip_prefix(&prefix))
            .is_some_and(|rest| normalise_title(rest) == wanted)
    });
    let from_event = event.is_some();
    if let Some(path) = existing {
        return Ok(NewMeeting {
            path,
            created: false,
            from_event,
        });
    }

    let path = format!("{folder}/{prefix}{}.md", file_name(&title));
    let mut fields: Vec<(&str, Value)> = vec![
        ("type", json!("meeting")),
        ("date", json!(date.to_string())),
        (STARTED_BY, json!(BY_OWNER)),
    ];
    if let Some(e) = &event {
        fields.push(("attendees", json!(e.attendees)));
        fields.push(("account", json!(e.account)));
        fields.push(("event_id", json!(e.event_id)));
        if !e.series_id.is_empty() {
            fields.push(("series_id", json!(e.series_id)));
        }
    }
    let mut frontmatter = HashMap::new();
    for (key, value) in fields {
        frontmatter.insert(key.to_string(), serde_yaml::to_value(value)?);
    }
    let note = Note {
        title,
        content: BODY.to_string(),
        path: path.clone(),
        frontmatter,
        note_type: None,
        tags: Vec::new(),
        pinned: false,
        source: None,
        embedding_status: None,
        created_at: None,
        updated_at: None,
        modified_at: now,
    };
    vault
        .write_note(&path, &note)
        .context("writing the meeting note")?;
    if from_event {
        Recorder::new(db.clone(), vault.vault_path().to_path_buf())
            .record(&path, &Writer::imported("intake"));
    }
    Ok(NewMeeting {
        path,
        created: true,
        from_event,
    })
}
