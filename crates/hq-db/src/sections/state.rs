//! State lines: plain lines in a note that say where something stands. They are read by rule, never
//! by a model, when the section index takes a note in.
//!
//! - `Status: live (2026-12-26)`
//! - `Decision (Name, 2026-12-23): ...`
//! - `Open (Name): ...`, closed by a later `Closed (2026-12-24): ...` in the same note
//! - `Result of [[plan]]: failed, stopped (2026-12-23)`
//! - `Supersedes [[old note]]`, or the `supersedes` and `superseded_by` properties

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use rusqlite::{Connection, params};

use crate::note_index::meta::{parse_front_matter, yaml_str_list};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateKind {
    Status,
    Decision,
    Open,
    Result,
    Supersedes,
    SupersededBy,
}

impl StateKind {
    pub fn as_str(self) -> &'static str {
        match self {
            StateKind::Status => "status",
            StateKind::Decision => "decision",
            StateKind::Open => "open",
            StateKind::Result => "result",
            StateKind::Supersedes => "supersedes",
            StateKind::SupersededBy => "superseded_by",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateLine {
    /// The line in the note's body, counted as `vault_read` counts them. 0 for a property.
    pub line: usize,
    pub kind: StateKind,
    /// The name in the brackets of a decision or an open question.
    pub who: Option<String>,
    pub date: Option<String>,
    /// What the line says after its label.
    pub text: String,
    /// The note a result or a replacement points at, as written in the link.
    pub target: Option<String>,
    /// An open question that a later `Closed` line answered.
    pub closed: bool,
    /// The line as it stands in the note, to find who first wrote it.
    pub raw: String,
}

/// Every state line of a note.
pub fn parse(raw: &str) -> Vec<StateLine> {
    let (front, body) = hq_core::frontmatter_utils::split_frontmatter(raw.trim_start());
    let mut found: Vec<StateLine> = Vec::new();
    let fields = parse_front_matter(front);
    for (key, kind) in [
        ("supersedes", StateKind::Supersedes),
        ("superseded_by", StateKind::SupersededBy),
    ] {
        for value in yaml_str_list(&fields, key) {
            let target = link_target(&value).unwrap_or_else(|| value.trim().to_string());
            if !target.is_empty() {
                found.push(StateLine {
                    line: 0,
                    kind,
                    who: None,
                    date: None,
                    text: String::new(),
                    target: Some(target),
                    closed: false,
                    raw: String::new(),
                });
            }
        }
    }
    let mut fenced = false;
    // Leading empty lines are not counted, as `vault_read` does not count them.
    for (at, line) in body.trim_start_matches(['\n', '\r']).lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let plain = unmarked(trimmed);
        if let Some(closed) = plain
            .strip_prefix("Closed (")
            .and_then(|rest| rest.split_once("):"))
            .filter(|(inside, _)| is_date(inside.trim()))
        {
            close(&mut found, closed.1);
            continue;
        }
        if let Some(mut read) = line_of(&plain) {
            read.line = at + 1;
            read.raw = line.trim().to_string();
            found.push(read);
        }
    }
    found
}

/// A line without its list mark, quote mark or bold stars.
fn unmarked(line: &str) -> String {
    let mut rest = line;
    loop {
        let before = rest;
        for mark in ["> ", "- ", "* ", "+ "] {
            rest = rest.strip_prefix(mark).unwrap_or(rest);
        }
        if let Some((number, after)) = rest.split_once(". ")
            && !number.is_empty()
            && number.len() <= 3
            && number.bytes().all(|b| b.is_ascii_digit())
        {
            rest = after;
        }
        if rest == before {
            break;
        }
    }
    rest.replace("**", "")
}

fn line_of(plain: &str) -> Option<StateLine> {
    let entry = |kind, who, date, text: &str, target| {
        Some(StateLine {
            line: 0,
            kind,
            who,
            date,
            text: text.trim().to_string(),
            target,
            closed: false,
            raw: String::new(),
        })
    };
    if let Some(rest) = plain.strip_prefix("Status:") {
        let (text, date) = dated_tail(rest)?;
        return entry(StateKind::Status, None, Some(date), text, None);
    }
    if let Some(rest) = plain.strip_prefix("Decision (") {
        let (inside, text) = rest.split_once("):")?;
        let (who, date) = match inside.rsplit_once(',') {
            Some((who, date)) => (Some(who.trim().to_string()), date.trim()),
            None => (None, inside.trim()),
        };
        if !is_date(date) {
            return None;
        }
        return entry(StateKind::Decision, who, Some(date.to_string()), text, None);
    }
    if let Some(rest) = plain.strip_prefix("Open (") {
        let (who, text) = rest.split_once("):")?;
        return entry(
            StateKind::Open,
            Some(who.trim().to_string()),
            None,
            text,
            None,
        );
    }
    if let Some(rest) = plain.strip_prefix("Result of ") {
        let (link, rest) = rest.split_once("]]")?;
        let target = link_target(&format!("{link}]]"))?;
        let (text, date) = dated_tail(rest.trim_start().strip_prefix(':')?)?;
        return entry(StateKind::Result, None, Some(date), text, Some(target));
    }
    if let Some(rest) = plain.strip_prefix("Supersedes ") {
        let rest = rest.trim_start_matches(':').trim_start();
        // Only a line that opens with the link: "Supersedes the old plan" is prose.
        if rest.starts_with("[[") {
            let target = link_target(rest)?;
            return entry(StateKind::Supersedes, None, None, "", Some(target));
        }
    }
    None
}

/// `text (2026-12-23)` as its two parts, a closing full stop allowed.
fn dated_tail(rest: &str) -> Option<(&str, String)> {
    let rest = rest.trim().trim_end_matches('.');
    let (text, date) = rest.strip_suffix(')')?.rsplit_once('(')?;
    let date = date.trim();
    (is_date(date) && !text.trim().is_empty()).then(|| (text.trim(), date.to_string()))
}

fn is_date(text: &str) -> bool {
    chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").is_ok()
}

/// The note named by the first `[[...]]` in `text`, without its heading or alias.
fn link_target(text: &str) -> Option<String> {
    let inner = text.split_once("[[")?.1.split_once("]]")?.0;
    let name = inner.split(['|', '#']).next()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Close the open question the text names, or else the nearest one still open.
fn close(found: &mut [StateLine], text: &str) {
    let asked: HashSet<String> = words(text);
    let open = found
        .iter()
        .enumerate()
        .filter(|(_, l)| l.kind == StateKind::Open && !l.closed);
    let named = open
        .clone()
        .map(|(i, l)| {
            let own = words(&l.text);
            let shared = own.intersection(&asked).count();
            (i, shared * 2 >= own.len().max(1), shared)
        })
        .filter(|(_, enough, _)| *enough)
        .max_by_key(|(_, _, shared)| *shared)
        .map(|(i, _, _)| i);
    if let Some(i) = named.or_else(|| open.map(|(i, _)| i).next_back()) {
        found[i].closed = true;
    }
}

fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 3)
        .map(str::to_lowercase)
        .collect()
}

pub(super) const TABLE: &str = "CREATE TABLE state_lines (
             path TEXT NOT NULL,
             line INTEGER NOT NULL,
             kind TEXT NOT NULL,
             who TEXT,
             date TEXT,
             text TEXT NOT NULL,
             target TEXT,
             closed INTEGER NOT NULL,
             raw TEXT NOT NULL
         );
         CREATE INDEX state_lines_path ON state_lines (path);
         CREATE INDEX state_lines_kind ON state_lines (kind);";

pub(super) fn store(index: &Connection, path: &str, raw: &str) -> Result<()> {
    for l in parse(raw) {
        index.execute(
            "INSERT INTO state_lines (path, line, kind, who, date, text, target, closed, raw)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                path,
                i64::try_from(l.line)?,
                l.kind.as_str(),
                l.who,
                l.date,
                l.text,
                l.target,
                l.closed,
                l.raw
            ],
        )?;
    }
    Ok(())
}

/// The lines of the given kinds, each with its note.
pub fn lines(index: &Connection, kinds: &[StateKind]) -> Result<Vec<(String, StateLine)>> {
    let mut stmt = index.prepare(
        "SELECT path, line, who, date, text, target, closed, raw FROM state_lines
          WHERE kind = ?1 ORDER BY path, line",
    )?;
    let mut all = Vec::new();
    for &kind in kinds {
        let rows = stmt.query_map([kind.as_str()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                StateLine {
                    line: usize::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                    kind,
                    who: r.get(2)?,
                    date: r.get(3)?,
                    text: r.get(4)?,
                    target: r.get(5)?,
                    closed: r.get(6)?,
                    raw: r.get(7)?,
                },
            ))
        })?;
        for row in rows {
            all.push(row?);
        }
    }
    Ok(all)
}

const UNDER_WAY: &[&str] = &[
    "paused", "parked", "draft", "blocked", "planned", "proposed", "waiting", "progress", "open",
];
const OVER: &[&str] = &[
    "done",
    "complete",
    "completed",
    "shipped",
    "merged",
    "stopped",
    "cancelled",
    "failed",
    "closed",
];

/// Whether the words say the thing is over, or under way. `None` when they say neither or both.
fn over(text: &str) -> Option<bool> {
    let lower = text.to_lowercase();
    let says = |list: &[&str]| {
        lower
            .split(|c: char| !c.is_alphabetic())
            .any(|w| list.contains(&w))
    };
    match (says(OVER), says(UNDER_WAY)) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// What to tell a writer whose title or first `Status:` line says one thing and a later state
/// line the other, such as "(paused)" above a line that says done.
pub fn disagreement(title: &str, raw: &str) -> Option<String> {
    let mut said = parse(raw)
        .into_iter()
        .filter(|l| matches!(l.kind, StateKind::Status | StateKind::Result) && l.target.is_none())
        .collect::<Vec<_>>();
    said.sort_by_key(|l| l.line);
    let (first, first_over, from) = match over(title) {
        Some(is) => ("the title".to_string(), is, 0),
        None => {
            let (at, line) = said
                .iter()
                .enumerate()
                .find(|(_, l)| l.kind == StateKind::Status)?;
            (format!("line {}", line.line), over(&line.text)?, at + 1)
        }
    };
    let later = said.get(from..)?.last()?;
    (over(&later.text)? != first_over).then(|| {
        format!(
            "Check the state: {first} and the later line {} (\"{}\") disagree. Update the one that \
             is out of date.",
            later.line, later.text
        )
    })
}

/// Who first wrote a state line, as far as the kept versions of its note can say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Typed {
    pub by: String,
    /// The version came from the owner's own app, so the words count as the owner's.
    pub owners: bool,
    pub on: String,
}

/// The first kept version of the note that holds `raw`. `None` when nothing was kept, or when old
/// versions may have been dropped, since a later writer could then pass for the first.
pub fn first_writer(main: &Connection, path: &str, raw: &str) -> Result<Option<Typed>> {
    let kept = crate::note_versions::list(main, path, 200)?;
    if raw.is_empty() || kept.len() >= usize::try_from(crate::note_versions::KEEP_VERSIONS)? {
        return Ok(None);
    }
    for version in kept.iter().rev() {
        let Some(text) = crate::note_versions::text_of(main, version.id)? else {
            continue;
        };
        if text.lines().any(|line| line.trim() == raw) {
            return Ok(
                (version.actor != crate::provenance::UNKNOWN).then(|| Typed {
                    by: version.actor.clone(),
                    owners: version.source_kind == crate::provenance::SourceKind::Human.as_str(),
                    on: version.at.chars().take(10).collect(),
                }),
            );
        }
    }
    Ok(None)
}

/// State lines, each with its note, and what they say about every note.
pub type Said = (Vec<(String, StateLine)>, Marks);

/// A result line that names a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub said_in: String,
    pub text: String,
    pub date: String,
}

impl Marks {
    /// What to say beside a note: its results, and what replaced it. A result names the note that
    /// says it under `path`, so the door that holds private notes back drops it whole.
    pub fn about(&self, path: &str) -> Option<serde_json::Value> {
        let mut said = serde_json::Map::new();
        if let Some(results) = self.results.get(path) {
            let lines: Vec<serde_json::Value> = results
                .iter()
                .map(|r| serde_json::json!({"text": r.text, "date": r.date, "path": r.said_in}))
                .collect();
            said.insert("result".into(), lines.into());
        }
        if let Some(by) = self.replaced.get(path) {
            said.insert("replaced_by".into(), by.as_str().into());
        }
        (!said.is_empty()).then(|| said.into())
    }
}

/// What the lines of the whole vault say about each note, with link names turned into paths.
#[derive(Debug, Default, Clone)]
pub struct Marks {
    /// A plan's results, newest first.
    pub results: HashMap<String, Vec<Outcome>>,
    /// A replaced note and the note that replaced it.
    pub replaced: HashMap<String, String>,
    /// Links that name no note, or more than one: the note that wrote it and the name.
    pub missing: Vec<(String, String)>,
    /// Notes that replace each other in a circle. They are not held back.
    pub circles: Vec<String>,
}

pub fn marks(index: &Connection) -> Result<Marks> {
    let said = lines(
        index,
        &[
            StateKind::Result,
            StateKind::Supersedes,
            StateKind::SupersededBy,
        ],
    )?;
    let mut marks = Marks::default();
    if said.is_empty() {
        return Ok(marks);
    }
    let names = Names::of(index)?;
    let mut replaced: HashMap<String, String> = HashMap::new();
    for (path, line) in said {
        let Some(name) = line.target.as_deref() else {
            continue;
        };
        let Some(other) = names.find(name) else {
            marks.missing.push((path, name.to_string()));
            continue;
        };
        if other == path {
            continue;
        }
        match line.kind {
            StateKind::Result => {
                marks
                    .results
                    .entry(other.to_string())
                    .or_default()
                    .push(Outcome {
                        said_in: path,
                        text: line.text,
                        date: line.date.unwrap_or_default(),
                    })
            }
            StateKind::Supersedes => {
                replaced.insert(other.to_string(), path);
            }
            _ => {
                replaced.insert(path, other.to_string());
            }
        }
    }
    for list in marks.results.values_mut() {
        list.sort_by(|a, b| b.date.cmp(&a.date));
    }
    let mut circles: Vec<String> = replaced
        .keys()
        .filter(|start| {
            let mut at: &str = start;
            let mut seen = HashSet::new();
            while let Some(next) = replaced.get(at) {
                if !seen.insert(at) {
                    return true;
                }
                at = next;
            }
            false
        })
        .cloned()
        .collect();
    circles.sort();
    for path in &circles {
        replaced.remove(path);
    }
    marks.circles = circles;
    marks.replaced = replaced;
    Ok(marks)
}

/// Every indexed note, by its path and by its file name.
struct Names {
    paths: HashSet<String>,
    stems: HashMap<String, Vec<String>>,
}

impl Names {
    fn of(index: &Connection) -> Result<Self> {
        let paths: HashSet<String> = index
            .prepare("SELECT path FROM notes")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut stems: HashMap<String, Vec<String>> = HashMap::new();
        for path in &paths {
            stems
                .entry(crate::search::title_from_path(path).to_lowercase())
                .or_default()
                .push(path.clone());
        }
        Ok(Self { paths, stems })
    }

    fn find(&self, name: &str) -> Option<&str> {
        let name = name.trim_end_matches(".md");
        for path in [
            format!("{name}.md"),
            format!("Notebooks/{name}.md"),
            name.to_string(),
        ] {
            if let Some(found) = self.paths.get(&path) {
                return Some(found);
            }
        }
        match self.stems.get(&name.to_lowercase())?.as_slice() {
            [one] => Some(one),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(body: &str) -> Vec<StateLine> {
        parse(body)
    }

    #[test]
    fn the_five_lines_are_read_with_their_parts() {
        let found = read(
            "# Plan\n\nStatus: live (2026-12-26)\n- **Decision (Sam, 2026-12-23):** buy the wire\n\
             Open (Sam): which gauge?\nResult of [[Old Plan|the plan]]: failed, stopped (2026-12-23).\n\
             Supersedes [[Older Note#Costs]]\n",
        );
        let kinds: Vec<_> = found.iter().map(|l| (l.kind, l.line)).collect();
        assert_eq!(
            kinds,
            [
                (StateKind::Status, 3),
                (StateKind::Decision, 4),
                (StateKind::Open, 5),
                (StateKind::Result, 6),
                (StateKind::Supersedes, 7),
            ]
        );
        assert_eq!(found[1].who.as_deref(), Some("Sam"));
        assert_eq!(found[1].text, "buy the wire");
        assert_eq!(found[3].target.as_deref(), Some("Old Plan"));
        assert_eq!(found[3].text, "failed, stopped");
        assert_eq!(found[4].target.as_deref(), Some("Older Note"));
    }

    #[test]
    fn prose_and_quoted_code_are_not_state() {
        assert!(
            read(
                "Status: we talked (at length)\nOpen: 9 to 5\nDecision (soon): none\n\
                 - `Decision (Sam, 2026-12-23): x`\n```\nOpen (Sam): in a block\n```\n\
                 Supersedes the old way of [[Doing]]\n"
            )
            .is_empty()
        );
    }

    #[test]
    fn a_closed_line_closes_the_question_it_names_or_else_the_last_one() {
        let found = read(
            "Open (Sam): which wire gauge?\nOpen (Sam): who digs the holes?\n\
             Closed (2026-12-24): wire gauge is twelve\nOpen (Sam): what colour?\n\
             Closed (2026-12-25): green\n",
        );
        let closed: Vec<_> = found.iter().map(|l| l.closed).collect();
        assert_eq!(closed, [true, false, true]);
    }

    #[test]
    fn a_title_or_first_status_that_a_later_line_contradicts_is_pointed_out() {
        let done = "Status: done (2026-03-04)\n";
        assert!(disagreement("Gate (paused)", done).is_some());
        assert!(disagreement("Gate", done).is_none());
        let both = "Status: blocked (2026-03-01)\n\nStatus: shipped (2026-03-04)\n";
        assert!(disagreement("Gate", both).unwrap().contains("line 3"));
        assert!(disagreement("Gate", "Status: live (2026-03-01)\n").is_none());
    }

    #[test]
    fn properties_count_as_replacements() {
        let found = read("---\nsuperseded_by: \"[[New Plan]]\"\n---\nBody\n");
        assert_eq!(found[0].kind, StateKind::SupersededBy);
        assert_eq!(found[0].target.as_deref(), Some("New Plan"));
    }
}
