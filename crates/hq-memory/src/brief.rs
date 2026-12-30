//! A brief: where a subject stands, what was decided, what changed, what is open and the sections
//! that say it, built by rule from the section index, the state lines and the change list. No
//! model is called, and no note is changed.

use anyhow::Result;
use chrono::{DateTime, Utc};
use hq_db::Database;
use hq_db::note_changes::{self, Change};
use hq_db::sections::state::{self, Marks, StateKind, StateLine};
use hq_db::sections::{Hit, SectionIndex, strength};
use hq_vault::VaultClient;
use rusqlite::Connection;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

use crate::packet_rules::{is_private, named_in, reads_outward};

/// Characters in a brief unless the caller asks for more or less.
pub const DEFAULT_BUDGET: usize = 6_000;
pub const MIN_BUDGET: usize = 2_000;
/// More than this and the gateway cuts the middle out of the answer.
pub const MAX_BUDGET: usize = 11_000;

/// Parts of one question searched on their own.
const PARTS: usize = 5;
/// Notes a brief draws on.
const NOTES: usize = 6;
/// How far back "what changed" looks with no date and no reader.
const RECENT_DAYS: i64 = 7;
/// The most change rows one brief walks.
const SCAN: usize = 20_000;
/// Set aside for the match report, the receipt and the keys.
const OVERHEAD: usize = 600;
/// The shortest piece of a section worth quoting.
const SECTION_MIN: usize = 300;

/// What is asked.
#[derive(Debug, Clone, Default)]
pub struct Ask {
    pub about: String,
    /// A day, `YYYY-MM-DD`: changes from then on.
    pub since: Option<String>,
    /// The reader's steady name, to start from where it last confirmed the change list.
    pub reader: Option<String>,
    /// The caller's own name, so its own writes are left out of what changed.
    pub me: Option<String>,
    pub budget: Option<usize>,
    /// Someone outside is asking.
    pub outside: bool,
    /// Each part's meaning as a vector with the model that made it, when this device embeds.
    pub vectors: HashMap<String, (Vec<f32>, String)>,
}

/// The separate questions in what was asked.
pub fn parts(about: &str) -> Vec<String> {
    let mut found: Vec<String> = about
        .split(['?', ';', '\n'])
        .map(|p| p.trim().trim_matches(['.', ',']).trim())
        .filter(|p| p.chars().filter(|c| c.is_alphanumeric()).count() >= 3)
        .map(str::to_string)
        .collect();
    found.dedup();
    found.truncate(PARTS);
    found
}

/// Which notes a caller must not be told of.
struct Door<'a> {
    vault: &'a VaultClient,
    about: &'a str,
    /// Someone outside asks, or the words read like writing for someone outside.
    outward: bool,
}

impl Door<'_> {
    fn hides(&self, path: &str) -> bool {
        self.outward
            && !named_in(self.about, path)
            && self
                .vault
                .read_note(path)
                .is_ok_and(|note| is_private(path, &note))
    }
}

/// The hits of every part taken in turn, so the first part cannot use the whole brief.
fn in_turn(lists: &[Vec<Hit>]) -> Vec<Hit> {
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    let mut seen = HashSet::new();
    (0..longest)
        .flat_map(|i| lists.iter().filter_map(move |l| l.get(i)))
        .filter(|h| seen.insert(h.path.clone()))
        .cloned()
        .collect()
}

fn size(value: &Value) -> usize {
    value.to_string().chars().count()
}

/// As many of `items` as fit in `cap` characters, at least one when any are given. Returns them,
/// the characters they take and how many were left out.
fn fit(items: Vec<Value>, cap: usize) -> (Vec<Value>, usize, usize) {
    let total = items.len();
    let mut used = 0;
    let mut kept = Vec::new();
    for item in items {
        let cost = size(&item);
        if !kept.is_empty() && used + cost > cap {
            break;
        }
        used += cost;
        kept.push(item);
    }
    let left = total - kept.len();
    (kept, used, left)
}

fn clip(text: &str, chars: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(chars) {
        Some((cut, _)) => format!("{}…", text[..cut].trim_end()),
        None => text.to_string(),
    }
}

/// A state line as the brief lists it.
fn line_entry(conn: &Connection, path: &str, line: &StateLine) -> Result<(Option<String>, Value)> {
    let typed = state::first_writer(conn, path, &line.raw)?;
    let day = line
        .date
        .clone()
        .or_else(|| typed.as_ref().map(|t| t.on.clone()));
    let mut out = Map::new();
    out.insert("path".into(), json!(path));
    out.insert("text".into(), json!(clip(&line.text, 300)));
    if let Some(who) = &line.who {
        out.insert("who".into(), json!(who));
    }
    if let Some(day) = &day {
        out.insert("date".into(), json!(day));
    }
    if line.kind == StateKind::Decision {
        if let Some(typed) = &typed {
            out.insert("typed_by".into(), json!(typed.by));
        }
        out.insert(
            "owners_words".into(),
            json!(typed.as_ref().is_some_and(|t| t.owners)),
        );
    }
    Ok((day, Value::Object(out)))
}

/// The state lines of one kind in these notes, newest first, or oldest first.
fn lines_of(
    conn: &Connection,
    lines: &[(String, StateLine)],
    notes: &[String],
    kind: StateKind,
    newest_first: bool,
) -> Result<Vec<Value>> {
    let mut found = Vec::new();
    for note in notes {
        for (path, line) in lines {
            if path == note && line.kind == kind && !line.closed {
                found.push(line_entry(conn, path, line)?);
            }
        }
    }
    found.sort_by(|a, b| {
        let order = a.0.cmp(&b.0);
        if newest_first { order.reverse() } else { order }
    });
    Ok(found.into_iter().map(|(_, v)| v).collect())
}

/// Where each note stands: its `Status:` line, and how its plan turned out.
fn stands(
    lines: &[(String, StateLine)],
    marks: &Marks,
    notes: &[String],
    door: &Door<'_>,
) -> Vec<Value> {
    let mut found = Vec::new();
    for note in notes {
        for result in marks.results.get(note).into_iter().flatten() {
            if !door.hides(&result.said_in) {
                found.push(json!({
                    "path": result.said_in,
                    "result_of": note,
                    "text": clip(&result.text, 300),
                    "date": result.date,
                }));
            }
        }
        // The first status line of a note is its headline.
        if let Some((path, line)) = lines
            .iter()
            .find(|(p, l)| p == note && l.kind == StateKind::Status)
        {
            let mut out = json!({"path": path, "text": clip(&line.text, 300)});
            if let Some(date) = &line.date {
                out["date"] = json!(date);
            }
            found.push(out);
        }
    }
    found
}

fn change_entry(change: &Change) -> Value {
    let mut out = Map::new();
    out.insert("path".into(), json!(change.path));
    if change.kind != "written" {
        out.insert("kind".into(), json!(change.kind));
    }
    if let Some(actor) = &change.actor {
        out.insert("by".into(), json!(actor));
    }
    out.insert("at".into(), json!(change.at));
    if let Some(reason) = &change.reason {
        out.insert("why".into(), json!(clip(reason, 160)));
    }
    Value::Object(out)
}

/// The newest change of each note after `start` that `wanted` keeps, newest first.
fn newest_changes(
    conn: &Connection,
    start: i64,
    area: Option<&str>,
    wanted: impl Fn(&Change) -> bool,
) -> Result<Vec<Change>> {
    let mut rows = note_changes::after(conn, start, area, SCAN)?;
    rows.reverse();
    let mut seen = HashSet::new();
    Ok(rows
        .into_iter()
        .filter(|c| !note_changes::is_housekeeping(&c.area) && wanted(c))
        .filter(|c| seen.insert(c.path.clone()))
        .collect())
}

/// Where "what changed" starts: the date asked for, else the reader's confirmed place, else the
/// last week.
fn start_of(conn: &Connection, ask: &Ask, now: DateTime<Utc>) -> Result<i64> {
    if let Some(day) = ask.since.as_deref() {
        let day = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .map_err(|_| anyhow::anyhow!("invalid `since`: give a day, YYYY-MM-DD"))?;
        let from = day.and_time(chrono::NaiveTime::MIN).and_utc();
        return note_changes::before(conn, from);
    }
    if let Some(reader) = &ask.reader
        && let Some(seen) = note_changes::confirmed(conn, reader)?
    {
        return Ok(seen);
    }
    note_changes::before(conn, now - chrono::Duration::days(RECENT_DAYS))
}

/// Changes to the notes the brief draws on, then to others in their areas.
fn changed(
    conn: &Connection,
    ask: &Ask,
    notes: &[String],
    door: &Door<'_>,
    now: DateTime<Utc>,
) -> Result<Vec<Value>> {
    let start = start_of(conn, ask, now)?;
    let areas: HashSet<String> = notes.iter().map(|n| note_changes::area_of(n)).collect();
    let mine = |c: &Change| c.actor.is_some() && (c.actor == ask.me || c.actor == ask.reader);
    let mut found = newest_changes(conn, start, None, |c| {
        areas.contains(&c.area) && !mine(c) && !(door.outward && c.private)
    })?;
    found.sort_by_key(|c| !notes.contains(&c.path));
    Ok(found
        .iter()
        .filter(|c| !door.hides(&c.path))
        .take(12)
        .map(change_entry)
        .collect())
}

/// What a brief's part called `name` holds.
pub fn part<'a>(brief: &'a Value, name: &str) -> &'a Value {
    brief["parts"]
        .as_array()
        .and_then(|parts| parts.iter().find_map(|p| p.get(name)))
        .unwrap_or(&Value::Null)
}

/// Build a brief. `about` must hold at least one word.
pub fn build(vault: &VaultClient, db: &Database, ask: &Ask, now: DateTime<Utc>) -> Result<Value> {
    let asked = parts(&ask.about);
    anyhow::ensure!(
        !asked.is_empty(),
        "`about` is required: say what the brief is for"
    );
    let budget = ask
        .budget
        .unwrap_or(DEFAULT_BUDGET)
        .clamp(MIN_BUDGET, MAX_BUDGET);
    let door = Door {
        vault,
        about: &ask.about,
        outward: ask.outside || reads_outward(&ask.about),
    };
    let index = SectionIndex::of_vault(vault.vault_path());
    db.with_conn(|conn| {
        let mut lists = Vec::new();
        let mut matches = Vec::new();
        let mut held: HashSet<String> = HashSet::new();
        let mut replaced: Vec<(String, String)> = Vec::new();
        for part in &asked {
            let meaning = ask
                .vectors
                .get(part)
                .map(|(v, model)| (v.as_slice(), model.as_str()));
            let Some(answer) = index.answer(conn, part, meaning, NOTES)? else {
                return Ok(json!({
                    "about": ask.about,
                    "note": "The index is not built yet (HQ builds it while charging). Use `find`.",
                }));
            };
            replaced.extend(answer.held_back);
            let (hidden, shown): (Vec<Hit>, Vec<Hit>) =
                answer.hits.into_iter().partition(|h| door.hides(&h.path));
            held.extend(hidden.into_iter().map(|h| h.path));
            matches.push(json!({"asked": part, "match": strength(&shown).as_str()}));
            lists.push(shown);
        }
        let mut hits = in_turn(&lists);
        hits.truncate(NOTES);
        let notes: Vec<String> = hits.iter().map(|h| h.path.clone()).collect();

        let kinds = [StateKind::Status, StateKind::Decision, StateKind::Open];
        let (lines, marks) = index.state(conn, &kinds)?.unwrap_or_default();

        let mut left = budget.saturating_sub(OVERHEAD);
        let mut out = Map::new();
        let mut omitted = Map::new();
        out.insert("about".into(), json!(ask.about));
        let groups = [
            ("stands", stands(&lines, &marks, &notes, &door), 15),
            (
                "decisions",
                lines_of(conn, &lines, &notes, StateKind::Decision, true)?,
                20,
            ),
            ("changed", changed(conn, ask, &notes, &door, now)?, 15),
            (
                "open",
                lines_of(conn, &lines, &notes, StateKind::Open, false)?,
                15,
            ),
        ];
        if ask.since.is_some()
            && start_of(conn, ask, now)? == 0
            && let Some(at) = note_changes::starts(conn)?
        {
            out.insert("changes_listed_from".into(), json!(at));
        }
        let mut used_paths: Vec<String> = Vec::new();
        // A list, so the parts arrive in the order a reader needs them.
        let mut told = Vec::new();
        for (name, items, share) in groups {
            let (kept, used, over) = fit(items, budget * share / 100);
            left = left.saturating_sub(used);
            if name != "changed" {
                used_paths.extend(
                    kept.iter()
                        .filter_map(|i| i["path"].as_str().map(str::to_string)),
                );
            }
            if over > 0 {
                omitted.insert(name.into(), json!(over));
            }
            told.push(json!({ name: kept }));
        }

        // What the other parts did not use goes to the sections.
        let writers = index.writers(conn, notes.iter().map(String::as_str));
        let each = (left / hits.len().max(1)).max(SECTION_MIN);
        let mut sections = Vec::new();
        for hit in &hits {
            if left < SECTION_MIN {
                break;
            }
            let mut section = json!({
                "path": hit.path,
                "heading": hit.heading,
                "lines": [hit.start_line, hit.end_line],
            });
            if let Some(by) = writers.get(&hit.path) {
                section["by"] = json!(by);
            }
            let room = each.min(left).saturating_sub(size(&section)).max(100);
            section["text"] = json!(clip(&hit.text, room));
            left = left.saturating_sub(size(&section));
            used_paths.push(hit.path.clone());
            sections.push(section);
        }
        if sections.len() < hits.len() {
            omitted.insert("sections".into(), json!(hits.len() - sections.len()));
        }
        told.push(json!({ "sections": sections }));
        out.insert("parts".into(), Value::Array(told));
        out.insert("match".into(), Value::Array(matches));

        let mut held_back = Map::new();
        if !held.is_empty() {
            held_back.insert("private".into(), json!(held.len()));
        }
        replaced.sort();
        replaced.dedup();
        let replaced: Vec<Value> = replaced
            .iter()
            .filter(|(old, by)| !door.hides(old) && !door.hides(by))
            .map(|(old, by)| json!({"path": old, "replaced_by": by}))
            .collect();
        if !replaced.is_empty() {
            held_back.insert("replaced".into(), Value::Array(replaced));
        }
        if !omitted.is_empty() {
            held_back.insert("over_budget".into(), Value::Object(omitted));
        }
        if !held_back.is_empty() {
            out.insert("held_back".into(), Value::Object(held_back));
        }
        out.insert(
            "receipt".into(),
            json!(receipt(conn, vault, &ask.about, used_paths, now)?),
        );
        Ok(Value::Object(out))
    })
}

fn version_of(vault: &VaultClient, path: &str) -> Option<String> {
    let raw = std::fs::read_to_string(vault.vault_path().join(path)).ok()?;
    Some(hq_db::search::content_hash(&raw))
}

/// Keep the versions this brief was built from, and name them.
fn receipt(
    conn: &Connection,
    vault: &VaultClient,
    about: &str,
    mut paths: Vec<String>,
    now: DateTime<Utc>,
) -> Result<String> {
    paths.sort();
    paths.dedup();
    let sources: Vec<(String, String)> = paths
        .into_iter()
        .filter_map(|p| version_of(vault, &p).map(|hash| (p, hash)))
        .collect();
    let mut digest = Sha256::new();
    digest.update(about.as_bytes());
    digest.update(now.timestamp_nanos_opt().unwrap_or_default().to_le_bytes());
    for (path, hash) in &sources {
        digest.update(path.as_bytes());
        digest.update(hash.as_bytes());
    }
    let id = format!("br-{}", &hex::encode(digest.finalize())[..16]);
    hq_db::brief_receipts::keep(conn, &id, &sources)?;
    Ok(id)
}

/// Which of a brief's sources have changed since it was built.
pub fn check(vault: &VaultClient, db: &Database, id: &str, outside: bool) -> Result<Value> {
    let Some(sources) = db.with_conn(|conn| hq_db::brief_receipts::sources(conn, id))? else {
        anyhow::bail!("no brief with that receipt is kept: ask for a new one");
    };
    let door = Door {
        vault,
        about: "",
        outward: outside,
    };
    let (mut changed, mut gone, mut same) = (Vec::new(), Vec::new(), 0);
    for (path, hash) in &sources {
        match version_of(vault, path) {
            _ if door.hides(path) => {}
            Some(now) if now == *hash => same += 1,
            Some(_) => changed.push(json!({"path": path})),
            None => gone.push(json!({"path": path})),
        }
    }
    Ok(json!({
        "receipt": id,
        "sources": sources.len(),
        "unchanged": same,
        "changed": changed,
        "gone": gone,
    }))
}

/// Whether a note is the front page of an area.
fn is_hub(vault: &VaultClient, path: &str) -> bool {
    let stem = hq_db::search::title_from_path(path);
    stem.ends_with("-Hub")
        || vault
            .read_note(path)
            .is_ok_and(|n| n.tags.iter().any(|t| t == "hub"))
}

/// What is true of a hub's area today, worked out as it is read: its status, the last five notes
/// changed and the open questions. Never saved, and no part of the note or its hash.
pub fn hub_top(
    vault: &VaultClient,
    db: &Database,
    path: &str,
    outside: bool,
    now: DateTime<Utc>,
) -> Result<Option<Value>> {
    let area = note_changes::area_of(path);
    if area == "(top)" || note_changes::is_housekeeping(&area) || !is_hub(vault, path) {
        return Ok(None);
    }
    let door = Door {
        vault,
        about: "",
        outward: outside,
    };
    let index = SectionIndex::of_vault(vault.vault_path());
    db.with_conn(|conn| {
        let start = note_changes::before(conn, now - chrono::Duration::days(30))?;
        let changes: Vec<Value> = newest_changes(conn, start, Some(&area), |c| {
            c.path != path && !(door.outward && c.private)
        })?
        .iter()
        .filter(|c| !door.hides(&c.path))
        .take(5)
        .map(change_entry)
        .collect();
        let kinds = [StateKind::Status, StateKind::Open];
        let (lines, marks) = index.state(conn, &kinds)?.unwrap_or_default();
        let here: Vec<&(String, StateLine)> = lines
            .iter()
            .filter(|(p, _)| {
                note_changes::area_of(p) == area
                    && !marks.replaced.contains_key(p)
                    && !door.hides(p)
            })
            .collect();
        // The hub's own status, else the newest one dated in the area.
        let status = here
            .iter()
            .find(|(p, l)| p == path && l.kind == StateKind::Status)
            .or_else(|| {
                here.iter()
                    .filter(|(_, l)| l.kind == StateKind::Status && l.date.is_some())
                    .max_by(|a, b| a.1.date.cmp(&b.1.date))
            })
            .map(|(p, l)| json!({"path": p, "text": clip(&l.text, 160), "date": l.date}));
        let mut open: Vec<_> = here
            .iter()
            .filter(|(_, l)| l.kind == StateKind::Open && !l.closed)
            .collect();
        open.sort_by(|a, b| a.1.date.cmp(&b.1.date).then_with(|| a.0.cmp(&b.0)));
        let open: Vec<Value> = open
            .iter()
            .take(5)
            .map(|(p, l)| json!({"path": p, "text": clip(&l.text, 160), "date": l.date}))
            .collect();
        if changes.is_empty() && open.is_empty() && status.is_none() {
            return Ok(None);
        }
        Ok(Some(json!({
            "added_by": "HQ, worked out now. Not part of the note.",
            "status": status,
            "last_changes": changes,
            "open": open,
        })))
    })
}

#[cfg(test)]
#[path = "brief_tests.rs"]
mod tests;
