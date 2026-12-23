//! Meeting notes: after a meeting, finds Gemini's notes document in the account's Drive, reads it
//! by rules (`hq_core::intake::notes`) and hands it to the router, which files one note and holds
//! the owner's actions as proposed tasks. Only meetings from the day this was switched on: old
//! meetings are never turned into tasks.

use std::collections::HashMap;
use std::sync::Mutex;

use anyhow::{Result, bail};
use async_trait::async_trait;
use chrono::{DateTime, Duration, NaiveDate, SecondsFormat, Utc};
use hq_core::config::IntakeAccount;
use hq_core::intake::notes::{self, MeetingNotes};
use hq_core::intake::{
    Item, Landing, MEETINGS_FOLDER, NoteDraft, Plan, Proposal, Source, finance, fingerprint,
    normalise_title,
};
use hq_db::calendar::{self, Event};
use hq_db::{Database, intake as rows, owner_prefs};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::calendar::{day_start, json_of};
use super::gws::Gws;
use super::router::{Adapter, Changes, Report, Router, run};

/// Where notes of a meeting about money go: a local-only folder.
pub(super) const MONEY_FOLDER: &str = "Notebooks/Finances/Meetings";
const DOC_MIME: &str = "application/vnd.google-apps.document";
const SHORTCUT_MIME: &str = "application/vnd.google-apps.shortcut";
const PAGE: u32 = 50;
/// A search looks this far back past the last one, for a document Drive listed late.
const OVERLAP_MINUTES: i64 = 60;
/// A document that still cannot be read or holds no notes after this long is let go.
const GIVE_UP_DAYS: i64 = 3;
/// A search this old runs again even when no meeting ended.
const IDLE_SEARCH_HOURS: i64 = 3;
/// Notes are looked for while the meeting ended between these.
const AFTER_END_MINUTES: (i64, i64) = (30, 240);

/// The cursor: the day intake started, and how far the search has come.
fn cursor_parts(cursor: &str) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let (first, upto) = cursor.split_once('|')?;
    let at = |s: &str| {
        DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|t| t.with_timezone(&Utc))
    };
    Some((at(first)?, at(upto)?))
}

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub(super) fn local_date(db: &Database, at: DateTime<Utc>) -> NaiveDate {
    match owner_prefs::timezone(db) {
        Some(tz) => at.with_timezone(&tz).date_naive(),
        None => at.with_timezone(&chrono::Local).date_naive(),
    }
}

/// Whether to search now: the first time, when a meeting of this account ended a little while
/// ago, or when the last search is old.
pub fn due(db: &Database, account: &str, now: DateTime<Utc>) -> Result<bool> {
    let source = Source::GeminiNotes.as_str();
    let cursor = db.with_conn(|c| rows::cursor(c, source, account))?;
    let Some((_, upto)) = cursor.as_deref().and_then(cursor_parts) else {
        return Ok(true);
    };
    if now - upto > Duration::hours(IDLE_SEARCH_HOURS) {
        return Ok(true);
    }
    let (soon, late) = AFTER_END_MINUTES;
    let from = (now - Duration::minutes(late)).timestamp();
    let to = (now - Duration::minutes(soon)).timestamp();
    let events = db.with_conn(|c| calendar::between(c, from, now.timestamp()))?;
    Ok(events
        .iter()
        .any(|e| e.account == account && !e.all_day && (from..=to).contains(&e.ends_at)))
}

#[derive(Debug, Clone)]
struct Listed {
    name: String,
    modified: DateTime<Utc>,
}

struct Notes<'a, G: Gws + ?Sized> {
    db: &'a Database,
    gws: &'a G,
    account: &'a IntakeAccount,
    owner_names: &'a [String],
    now: DateTime<Utc>,
    listed: Mutex<HashMap<String, Listed>>,
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The id and name of the document a search hit stands for.
fn document(file: &Value) -> Option<(String, String)> {
    let name = text(file, "name").to_string();
    let id = match text(file, "mimeType") {
        DOC_MIME => text(file, "id"),
        SHORTCUT_MIME => {
            let target = file.get("shortcutDetails")?;
            if text(target, "targetMimeType") != DOC_MIME {
                return None;
            }
            text(target, "targetId")
        }
        _ => return None,
    };
    (!id.is_empty()).then(|| (id.to_string(), name))
}

fn search_args(since: DateTime<Utc>) -> Vec<String> {
    let params = json!({
        "q": format!(
            "name contains 'Notes by Gemini' and modifiedTime > '{}' and trashed = false",
            stamp(since)
        ),
        "orderBy": "modifiedTime",
        "pageSize": PAGE,
        "includeItemsFromAllDrives": true,
        "supportsAllDrives": true,
        "fields": "nextPageToken,files(id,name,mimeType,modifiedTime,shortcutDetails(targetId,targetMimeType))",
    });
    ["drive", "files", "list", "--params"]
        .into_iter()
        .map(String::from)
        .chain([params.to_string()])
        .collect()
}

#[async_trait]
impl<G: Gws + ?Sized> Adapter for Notes<'_, G> {
    fn source(&self) -> Source {
        Source::GeminiNotes
    }

    fn account(&self) -> &str {
        &self.account.label
    }

    async fn list_changes(&self, cursor: Option<&str>) -> Result<Changes> {
        let Some((first, upto)) = cursor.and_then(cursor_parts) else {
            // Switched on now: nothing from before is looked at.
            return Ok(Changes {
                refs: Vec::new(),
                cursor: Some(format!("{}|{}", stamp(self.now), stamp(self.now))),
            });
        };
        let out = self.gws.run(self.account, &search_args(upto)).await?;
        let Some(answer) = json_of(&out.stdout).filter(|_| !out.truncated) else {
            bail!("gws did not answer the search for meeting notes");
        };
        let files = answer
            .get("files")
            .and_then(Value::as_array)
            .map_or(&[] as &[Value], Vec::as_slice);
        let first_day = local_date(self.db, first);
        let mut refs = Vec::new();
        let mut listed = self.listed.lock().expect("listed documents");
        let mut newest = None;
        for file in files {
            let modified = DateTime::parse_from_rfc3339(text(file, "modifiedTime"))
                .map_or(self.now, |t| t.with_timezone(&Utc));
            newest = newest.max(Some(modified));
            let Some((id, name)) = document(file) else {
                continue;
            };
            if notes::doc_name(&name).is_none_or(|(_, date)| date < first_day) {
                continue;
            }
            if listed
                .insert(id.clone(), Listed { name, modified })
                .is_none()
            {
                refs.push(id);
            }
        }
        // More than one page: come only as far as what was listed.
        let next = match newest {
            Some(newest) if answer.get("nextPageToken").is_some() => newest,
            _ => (self.now - Duration::minutes(OVERLAP_MINUTES)).max(upto),
        };
        Ok(Changes {
            refs,
            cursor: Some(format!("{}|{}", stamp(first), stamp(next))),
        })
    }

    async fn fetch(&self, reference: &str) -> Result<Option<Item>> {
        let listed = self
            .listed
            .lock()
            .expect("listed documents")
            .get(reference)
            .cloned();
        let Some(listed) = listed else {
            return Ok(None);
        };
        let Some((title, date)) = notes::doc_name(&listed.name) else {
            return Ok(None);
        };
        let old = self.now - listed.modified > Duration::days(GIVE_UP_DAYS);
        let skipped = |reason: &str| {
            Some(Item {
                source: Source::GeminiNotes,
                account: self.account.label.clone(),
                external_id: reference.to_string(),
                fingerprint: None,
                finance: false,
                plan: Plan::Skip(reason.to_string()),
            })
        };
        let markdown = match self.gws.export(self.account, reference).await {
            Ok(markdown) => markdown,
            Err(_) if old => return Ok(skipped("unreadable")),
            Err(e) => return Err(e),
        };
        let read = notes::parse(&markdown, self.owner_names);
        if read.is_empty() {
            return Ok(if old { skipped("no notes") } else { None });
        }
        let event = self.event_of(&title, date)?;
        let origin = Origin {
            source: Source::GeminiNotes,
            account: &self.account.label,
            id: reference,
            tag: "gemini",
            footer: format!(
                "From the meeting's notes document: https://docs.google.com/document/d/{reference}"
            ),
            link: Some((hq_db::tasks::LINK_DOC.to_string(), reference.to_string())),
            money: false,
        };
        Ok(Some(item(
            &origin,
            &title,
            date,
            &read,
            event.as_ref(),
            self.owner_names,
        )))
    }
}

impl<G: Gws + ?Sized> Notes<'_, G> {
    /// The calendar event of this meeting: same day, same title.
    fn event_of(&self, title: &str, date: NaiveDate) -> Result<Option<Event>> {
        let from = day_start(self.db, date).timestamp();
        let to = day_start(self.db, date + Duration::days(1)).timestamp();
        let wanted = normalise_title(title);
        Ok(self
            .db
            .with_conn(|c| calendar::between(c, from, to))?
            .into_iter()
            .find(|e| normalise_title(&e.title) == wanted))
    }
}

fn action_id(doc: &str, text: &str) -> String {
    let hash = Sha256::digest(normalise_title(text).as_bytes());
    format!("meet:{doc}:{}", hex::encode(&hash[..6]))
}

/// Where a meeting's notes came from, as its note and tasks record it.
pub(super) struct Origin<'a> {
    pub source: Source,
    pub account: &'a str,
    /// The source's own id of the notes.
    pub id: &'a str,
    /// The note's `source` field.
    pub tag: &'a str,
    /// The note's last line.
    pub footer: String,
    /// A `task_links` kind and ref for each proposed task.
    pub link: Option<(String, String)>,
    /// Already known to be about money.
    pub money: bool,
}

/// The note and proposals of one meeting.
pub(super) fn item(
    origin: &Origin<'_>,
    title: &str,
    date: NaiveDate,
    read: &MeetingNotes,
    event: Option<&Event>,
    owner_names: &[String],
) -> Item {
    let (account, doc) = (origin.account, origin.id);
    let money = origin.money
        || finance::is_finance(&[title])
        || read
            .summary
            .iter()
            .chain(&read.decisions)
            .chain(read.actions.iter().map(|a| &a.text))
            .any(|line| finance::has_amount(line));
    let (mine, others): (Vec<_>, Vec<_>) = read
        .actions
        .iter()
        .partition(|a| notes::is_owners(&a.owners, owner_names));

    let mut body = String::new();
    let mut section = |heading: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            body.push_str(&format!("## {heading}\n\n{}\n\n", lines.join("\n")));
        }
    };
    section("Summary", read.summary.clone());
    section(
        "Decisions",
        read.decisions.iter().map(|d| format!("- {d}")).collect(),
    );
    section(
        "Your actions",
        mine.iter().map(|a| format!("- {}", a.text)).collect(),
    );
    let (waiting, unassigned): (Vec<_>, Vec<_>) =
        others.into_iter().partition(|a| !a.owners.is_empty());
    section(
        "Waiting on",
        waiting
            .iter()
            .map(|a| format!("- {}: {}", a.owners.join(", "), a.text))
            .collect(),
    );
    section(
        "Other actions",
        unassigned.iter().map(|a| format!("- {}", a.text)).collect(),
    );
    body.push_str(&format!("{}\n", origin.footer));

    let attendees = event.map_or_else(|| read.invited.clone(), |e| e.attendees.clone());
    let mut frontmatter = vec![
        ("type".to_string(), json!("meeting")),
        ("date".to_string(), json!(date.to_string())),
        ("source".to_string(), json!(origin.tag)),
        ("account".to_string(), json!(account)),
        ("attendees".to_string(), json!(attendees)),
    ];
    if let Some(event) = event {
        frontmatter.push(("event_id".to_string(), json!(event.event_id)));
        if !event.series_id.is_empty() {
            frontmatter.push(("series_id".to_string(), json!(event.series_id)));
        }
    }

    // A money meeting's actions stay in its note: a task list is read far more widely.
    let proposals = if money {
        Vec::new()
    } else {
        mine.iter()
            .map(|a| {
                let when = notes::when(&a.text, date);
                Proposal {
                    title: notes::task_title(&a.text),
                    description: format!("{}\n\nFrom the meeting \"{title}\" on {date}.", a.text),
                    due: when.due,
                    start: when.start,
                    initiative_hint: Some(title.to_string()),
                    external_id: action_id(doc, &a.text),
                    link: origin.link.clone(),
                }
            })
            .collect()
    };
    Item {
        source: origin.source,
        account: account.to_string(),
        external_id: doc.to_string(),
        fingerprint: Some(fingerprint(title, date)),
        finance: money,
        plan: Plan::Land(Landing {
            note: Some(NoteDraft {
                folder: if money { MONEY_FOLDER } else { MEETINGS_FOLDER }.to_string(),
                date,
                title: title.to_string(),
                source_ref: doc.to_string(),
                frontmatter,
                body,
            }),
            proposals,
        }),
    }
}

/// One search of one account, and the landing of what it found.
pub async fn pass<G: Gws + ?Sized>(
    router: &Router,
    gws: &G,
    account: &IntakeAccount,
    owner_names: &[String],
    now: DateTime<Utc>,
) -> Result<Report> {
    let db = router.db().clone();
    let adapter = Notes {
        db: &db,
        gws,
        account,
        owner_names,
        now,
        listed: Mutex::new(HashMap::new()),
    };
    run(router, &adapter, now).await
}
