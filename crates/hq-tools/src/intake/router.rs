//! Lands one item, and runs one adapter from its cursor.

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hq_core::intake::{Item, Landing, NoteDraft, Plan, Privacy, Proposal, Source, normalise_title};
use hq_core::types::Note;
use hq_db::Database;
use hq_db::intake::{self as rows, IntakeItem};
use hq_db::tasks as t;
use hq_tool_api::util::generate_id;
use hq_vault::VaultClient;

use super::new_meeting::{BY_OWNER, STARTED_BY};
use crate::provenance::{Recorder, Writer};
use crate::tasks::{Placement, create_task_in};

/// Who files and holds a proposed task.
pub const PROPOSED_BY: &str = "rule:intake";
/// The assignee a proposed task gets: it is the owner's commitment, so no agent's queue takes it
/// once accepted.
const OWNER: &str = "owner";
/// Most tasks one item may propose, so one long meeting cannot flood the list.
const MAX_PROPOSALS: usize = 8;
const MAX_NAME_CHARS: usize = 80;
/// Initiative names shorter than this match too much to be a hint.
const MIN_HINT_CHARS: usize = 4;

/// What a source changed since its cursor.
#[derive(Debug, Clone, Default)]
pub struct Changes {
    /// Ids, newest work last.
    pub refs: Vec<String>,
    /// Where to read from next time.
    pub cursor: Option<String>,
}

/// One source and account.
#[async_trait]
pub trait Adapter: Send + Sync {
    fn source(&self) -> Source;
    fn account(&self) -> &str;
    /// Ids and nothing else: cheap to call.
    async fn list_changes(&self, cursor: Option<&str>) -> Result<Changes>;
    /// Reads one thing and classifies it by rules. `None` when it is not ready yet (a document
    /// still being written); it is asked for again.
    async fn fetch(&self, reference: &str) -> Result<Option<Item>>;
}

/// What became of an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Landed {
    /// This source already handed it over.
    Duplicate,
    /// Another source landed the same thing; this one points at it.
    Merged(String),
    Skipped(String),
    Filed {
        note: Option<String>,
        /// Display ids of the tasks newly proposed.
        proposed: Vec<String>,
    },
}

/// What one run of an adapter did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub landed: usize,
    pub proposed: usize,
    /// Not ready or failed: read again next time.
    pub waiting: usize,
}

#[derive(Clone)]
pub struct Router {
    db: Arc<Database>,
    vault: Arc<VaultClient>,
}

fn stamp(now: DateTime<Utc>) -> String {
    now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

impl Router {
    pub fn new(db: Arc<Database>, vault: Arc<VaultClient>) -> Self {
        Self { db, vault }
    }

    pub fn db(&self) -> &Arc<Database> {
        &self.db
    }

    /// Whether this source already handed `external_id` over; a repeat only moves its last
    /// sighting, so nothing is fetched twice.
    pub fn seen(
        &self,
        source: Source,
        account: &str,
        external_id: &str,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        self.db.with_conn(|c| {
            let Some(found) = rows::get(c, source.as_str(), account, external_id)? else {
                return Ok(false);
            };
            rows::record(c, &found, &stamp(now))?;
            Ok(true)
        })
    }

    /// Lands one item. Safe to repeat after a crash at any point.
    pub fn land(&self, item: &Item, now: DateTime<Utc>) -> Result<Landed> {
        if self.seen(item.source, &item.account, &item.external_id, now)? {
            return Ok(Landed::Duplicate);
        }
        if let Some(fp) = &item.fingerprint
            && let Some(other) = self.db.with_conn(|c| rows::landed_by_fingerprint(c, fp))?
        {
            self.record(item, &other.landed_as, &other.privacy, now)?;
            return Ok(Landed::Merged(other.landed_as));
        }
        let landing = match &item.plan {
            Plan::Skip(reason) => return self.skip(item, reason, now),
            Plan::Land(landing) => landing,
        };
        let privacy = landing
            .note
            .as_ref()
            .map_or(Privacy::Open, |n| Privacy::for_folder(&n.folder));
        // Money lands only where nothing leaves the device.
        if item.finance && privacy != Privacy::LocalOnly {
            return self.skip(item, "finance", now);
        }
        self.file(item, landing, privacy, now)
    }

    fn skip(&self, item: &Item, reason: &str, now: DateTime<Utc>) -> Result<Landed> {
        let privacy = if item.finance {
            Privacy::LocalOnly
        } else {
            Privacy::Open
        };
        self.record(item, &format!("skipped:{reason}"), privacy.as_str(), now)?;
        Ok(Landed::Skipped(reason.to_string()))
    }

    fn record(
        &self,
        item: &Item,
        landed_as: &str,
        privacy: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let row = IntakeItem {
            source: item.source.as_str().into(),
            account: item.account.clone(),
            external_id: item.external_id.clone(),
            fingerprint: item.fingerprint.clone(),
            landed_as: landed_as.to_string(),
            privacy: privacy.to_string(),
        };
        self.db.with_conn(|c| rows::record(c, &row, &stamp(now)))
    }

    fn file(
        &self,
        item: &Item,
        landing: &Landing,
        privacy: Privacy,
        now: DateTime<Utc>,
    ) -> Result<Landed> {
        let note = landing
            .note
            .as_ref()
            .map(|draft| self.note_for(draft))
            .transpose()?;
        let mut proposed = Vec::new();
        let mut first_task = None;
        for proposal in landing.proposals.iter().take(MAX_PROPOSALS) {
            let (task, created) = self.propose(proposal, note.as_deref())?;
            first_task.get_or_insert_with(|| task.id.clone());
            if created {
                proposed.push(task.display_id);
            }
        }
        let landed_as = match (&note, first_task) {
            (Some(path), _) => path.clone(),
            (None, Some(task)) => format!("task:{task}"),
            (None, None) => return self.skip(item, "empty", now),
        };
        self.record(item, &landed_as, privacy.as_str(), now)?;
        Ok(Landed::Filed { note, proposed })
    }

    /// The vault's own note for this draft, or a new one. A note that exists is left as it is.
    fn note_for(&self, draft: &NoteDraft) -> Result<String> {
        // Minutes drafted from captions exist nowhere else, so a note someone else wrote under
        // the same name must not swallow them.
        let drafted_here = draft
            .frontmatter
            .iter()
            .any(|(key, value)| key == "source" && value == "captions");
        let beside = match self.existing_note(draft)? {
            // The owner's own note is theirs: the source's notes go beside it.
            Some(found) if self.typed_by_owner(&found) => Some((found, "Your own notes")),
            Some(found) if drafted_here && !self.names(&found, &draft.source_ref) => {
                Some((found, "Other notes of this meeting"))
            }
            Some(found) => return Ok(found),
            None => None,
        };
        let mut name = file_name(&draft.title);
        let mut body = draft.body.clone();
        if let Some((path, label)) = &beside
            && let Some(stem) = Path::new(path).file_stem().and_then(|s| s.to_str())
        {
            name.push_str(" (minutes)");
            body.push_str(&format!("\n{label}: [[{stem}]]\n"));
        }
        let mut path = format!("{}/{} - {name}.md", draft.folder, draft.date);
        let mut n = 2;
        while self.vault.note_exists(&path) {
            path = format!("{}/{} - {name} ({n}).md", draft.folder, draft.date);
            n += 1;
        }
        let mut frontmatter = draft.frontmatter.clone();
        frontmatter.push(("source_ref".to_string(), draft.source_ref.clone().into()));
        self.write_imported(&path, &draft.title, &frontmatter, body)?;
        Ok(path)
    }

    pub(super) fn note_exists(&self, path: &str) -> bool {
        self.vault.note_exists(path)
    }

    pub(super) fn read_note(&self, path: &str) -> Option<Note> {
        self.vault.read_note(path).ok()
    }

    /// Writes a note made of outside text, and records it as such.
    pub(super) fn write_imported(
        &self,
        path: &str,
        title: &str,
        fields: &[(String, serde_json::Value)],
        body: String,
    ) -> Result<()> {
        let mut frontmatter = std::collections::HashMap::new();
        for (key, value) in fields {
            frontmatter.insert(key.clone(), serde_yaml::to_value(value)?);
        }
        let note = Note {
            title: title.to_string(),
            content: body,
            path: path.to_string(),
            frontmatter,
            note_type: None,
            tags: Vec::new(),
            pinned: false,
            source: None,
            embedding_status: None,
            created_at: None,
            updated_at: None,
            modified_at: Utc::now(),
        };
        self.vault.write_note(path, &note)?;
        Recorder::new(self.db.clone(), self.vault.vault_path().to_path_buf())
            .record(path, &Writer::imported("intake"));
        Ok(())
    }

    /// A note in the draft's folder that names the document, or has the same date and title.
    fn existing_note(&self, draft: &NoteDraft) -> Result<Option<String>> {
        let paths = self.vault.list_notes_recursive(&draft.folder)?;
        // A short id would match by chance.
        if draft.source_ref.len() >= 16 {
            let names_it = paths.iter().find(|p| self.names(p, &draft.source_ref));
            if let Some(found) = names_it {
                return Ok(Some(found.clone()));
            }
        }
        let prefix = format!("{} - ", draft.date);
        let title = normalise_title(&draft.title);
        Ok(paths.into_iter().find(|p| {
            Path::new(p)
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|stem| stem.strip_prefix(&prefix))
                .is_some_and(|rest| normalise_title(rest) == title)
        }))
    }

    fn names(&self, path: &str, source_ref: &str) -> bool {
        std::fs::read_to_string(self.vault.vault_path().join(path))
            .is_ok_and(|raw| raw.contains(source_ref))
    }

    fn typed_by_owner(&self, path: &str) -> bool {
        self.vault.read_note(path).is_ok_and(|note| {
            note.frontmatter.get(STARTED_BY).and_then(|v| v.as_str()) == Some(BY_OWNER)
        })
    }

    /// Files a proposal: held, tagged, marked as made of outside text and linked to its source.
    /// One transaction, so no queue ever sees it unheld.
    fn propose(&self, proposal: &Proposal, note: Option<&str>) -> Result<(t::Task, bool)> {
        self.db.with_conn(|c| {
            t::in_write_tx(c, |c| {
                for space in t::list_spaces(c)? {
                    if let Some(task) = t::find_by_external_id(c, &space.id, &proposal.external_id)?
                    {
                        return Ok((task, false));
                    }
                }
                let initiative = match &proposal.initiative_hint {
                    Some(hint) => hinted_initiative(c, hint)?,
                    None => None,
                };
                let due = proposal.due.map(|d| d.to_string());
                let start = proposal.start.map(|d| d.to_string());
                let tags = [t::TAG_PROPOSED.to_string()];
                let owner = [OWNER.to_string()];
                let (task, created) = create_task_in(
                    c,
                    &generate_id("tk"),
                    initiative.as_deref(),
                    &Placement {
                        space_id: "personal",
                        folder_name: None,
                        initiative_name: "Inbox",
                    },
                    &t::NewTask {
                        title: &proposal.title,
                        description: &proposal.description,
                        due_date: due.as_deref(),
                        start_date: start.as_deref(),
                        tags: &tags,
                        assignees: &owner,
                        created_by: PROPOSED_BY,
                        external_id: Some(&proposal.external_id),
                        ..Default::default()
                    },
                )?;
                if !created {
                    return Ok((task, false));
                }
                t::propose_task(c, &task.id, PROPOSED_BY, Some("from a meeting's notes"))?;
                t::mark_origin_tainted(c, &task.id)?;
                let note_link = note.map(|p| (t::LINK_VAULT_NOTE, p));
                let source_link = proposal
                    .link
                    .as_ref()
                    .map(|(k, r)| (k.as_str(), r.as_str()));
                for (kind, reference) in note_link.into_iter().chain(source_link) {
                    t::add_task_link(
                        c,
                        &task.id,
                        kind,
                        reference,
                        "",
                        Some(t::DIRECTION_ORIGIN),
                        PROPOSED_BY,
                    )?;
                }
                Ok((task, true))
            })
        })
    }
}

/// The initiative whose name appears, as whole words, in `hint`; the longest one wins.
fn hinted_initiative(conn: &rusqlite::Connection, hint: &str) -> Result<Option<String>> {
    let hint = format!(" {} ", normalise_title(hint));
    Ok(t::list_initiatives(conn, None, None)?
        .into_iter()
        .filter_map(|i| {
            let name = normalise_title(&i.name);
            (name.len() >= MIN_HINT_CHARS && name != "inbox" && hint.contains(&format!(" {name} ")))
                .then_some((name.len(), i.id))
        })
        .max_by_key(|(len, _)| *len)
        .map(|(_, id)| id))
}

/// A title as a file name: nothing a path, a link or a sync tool reads as its own.
pub(super) fn file_name(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let words = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = words.chars().take(MAX_NAME_CHARS).collect();
    let short = short.trim().trim_start_matches('.').to_string();
    if short.is_empty() {
        "Untitled".into()
    } else {
        short
    }
}

/// Reads what `adapter`'s source changed and lands it. The cursor moves only when everything
/// listed was dealt with, so a failure is retried; what already landed is not fetched again.
pub async fn run<A: Adapter>(router: &Router, adapter: &A, now: DateTime<Utc>) -> Result<Report> {
    let (source, account) = (adapter.source(), adapter.account());
    let cursor = router
        .db
        .with_conn(|c| rows::cursor(c, source.as_str(), account))?;
    let changes = adapter.list_changes(cursor.as_deref()).await?;
    let mut report = Report::default();
    for reference in &changes.refs {
        if router.seen(source, account, reference, now)? {
            continue;
        }
        let item = match adapter.fetch(reference).await {
            Ok(Some(item)) => item,
            Ok(None) => {
                report.waiting += 1;
                continue;
            }
            Err(e) => {
                tracing::warn!(source = source.as_str(), error = %e, "intake: could not read an item");
                report.waiting += 1;
                continue;
            }
        };
        match router.land(&item, now) {
            Ok(Landed::Filed { proposed, .. }) => {
                report.landed += 1;
                report.proposed += proposed.len();
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(source = source.as_str(), error = %e, "intake: could not file an item");
                report.waiting += 1;
            }
        }
    }
    if report.waiting == 0
        && let Some(next) = changes.cursor
    {
        router
            .db
            .with_conn(|c| rows::set_cursor(c, source.as_str(), account, &next, &stamp(now)))?;
    }
    Ok(report)
}
