//! HQ's identity note: what it is, what it can do, what it is doing, what it has learned and what
//! it intends, as one readable note at `_system/IDENTITY.md` with a history anyone can open.
//!
//! The note is for the owner to read. It is not added to any prompt, so it never costs a token
//! per turn: what a session runs on stays `_system/SOUL.md` (values and boundaries, owner only).
//!
//! Who may change which part:
//!
//! | Section | Written by |
//! |---|---|
//! | What I am, What I intend | the owner only |
//! | What I can do, What I'm doing now, Recent changes | code, from the capability list and task counts |
//! | What I've learned | HQ, through `identity_note learn`, one plain line at a time |
//!
//! Nothing a model wrote from outside text reaches the note. The learned lines are refused for a
//! session that has read outside text (`hq_agent::governance`), they are short plain text (no
//! addresses, markup or secrets-shaped strings), and the generated sections hold counts and the
//! fixed capability wording, never a task title or any text a person or page wrote.
//!
//! History: before HQ or the owner changes the note, the text on disk is kept as a snapshot in
//! `_system/history/identity/` (so an owner's edit made in the Notes app is kept too), and the
//! new text is kept after. Generated sections do not count as a change, so the 6-hourly refresh
//! leaves no history of its own. The note ends with its own "Recent changes" list.

mod tool;

pub use tool::{TOOL, create_identity_note_tools};

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};

/// Where the note lives, relative to the vault.
pub const NOTE_PATH: &str = "_system/IDENTITY.md";
const HISTORY_DIR: &str = "_system/history/identity";
/// Snapshots kept. Older ones are removed; the note's own list covers only the last few anyway.
const KEEP_SNAPSHOTS: usize = 120;
/// Lines in "What I've learned"; older lines stay in the snapshots.
const MAX_LEARNED: usize = 25;
const LEARNED_MIN_CHARS: usize = 8;
pub const LEARNED_MAX_CHARS: usize = 280;
const RECENT_LINES: usize = 10;
/// Lines of "What I can do".
const MAX_CAN_DO: usize = 14;

const FRONTMATTER: &str =
    "---\ntitle: Who HQ is\nnoteType: system-file\nfileName: identity\npinned: true\n---\n";
const HEAD: &str = "# Who HQ is\n\nThis is what HQ believes it is and what it is up to, in its own words. The owner writes \"What I am\" and \"What I intend\". HQ writes \"What I've learned\". Code rebuilds \"What I can do\", \"What I'm doing now\" and \"Recent changes\" from what is true on this install. Values and boundaries are in SOUL.md, which only the owner changes.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    WhatIAm,
    CanDo,
    DoingNow,
    Learned,
    Intend,
    Recent,
}

impl Section {
    const ALL: [Section; 6] = [
        Section::WhatIAm,
        Section::CanDo,
        Section::DoingNow,
        Section::Learned,
        Section::Intend,
        Section::Recent,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Section::WhatIAm => "What I am",
            Section::CanDo => "What I can do",
            Section::DoingNow => "What I'm doing now",
            Section::Learned => "What I've learned",
            Section::Intend => "What I intend",
            Section::Recent => "Recent changes",
        }
    }

    fn generated(self) -> bool {
        matches!(self, Section::CanDo | Section::DoingNow | Section::Recent)
    }

    fn default_body(self) -> &'static str {
        match self {
            Section::WhatIAm => {
                "HQ, the owner's assistant. I keep the owner's notes and tasks, start and watch coding helpers on connected computers, make documents, and tell the owner what needs them. I work for one person and keep their data on their own devices."
            }
            Section::CanDo => "_Not built yet._",
            Section::DoingNow => "_Not built yet._",
            Section::Learned => {
                "_Nothing yet. HQ adds a line here when it learns how the owner likes things done._"
            }
            Section::Intend => "_The owner writes this: what HQ should be working toward._",
            Section::Recent => "_No changes yet._",
        }
    }

    fn from_title(title: &str) -> Option<Section> {
        Section::ALL
            .into_iter()
            .find(|s| s.title().eq_ignore_ascii_case(title.trim()))
    }
}

/// Who made a change, for the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Owner,
    Hq,
    /// The refresh of the generated sections. Never snapshotted.
    Auto,
}

impl Who {
    fn word(self) -> &'static str {
        match self {
            Who::Owner => "owner",
            Who::Hq => "hq",
            Who::Auto => "auto",
        }
    }
}

/// The note as sections, in the order they are written. Text before the first `##` is `head`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doc {
    head: String,
    /// `(title, body)`; titles that are not one of the six are kept as the owner wrote them.
    sections: Vec<(String, String)>,
}

impl Doc {
    pub fn parse(raw: &str) -> Doc {
        let body = hq_core::frontmatter_utils::strip_frontmatter(raw);
        let mut head = String::new();
        let mut sections: Vec<(String, String)> = Vec::new();
        for line in body.lines() {
            if let Some(title) = line.strip_prefix("## ") {
                sections.push((title.trim().to_string(), String::new()));
            } else if let Some((_, text)) = sections.last_mut() {
                text.push_str(line);
                text.push('\n');
            } else {
                head.push_str(line);
                head.push('\n');
            }
        }
        for (_, text) in &mut sections {
            *text = text.trim().to_string();
        }
        let mut doc = Doc {
            head: head.trim().to_string(),
            sections,
        };
        doc.fill_missing();
        doc
    }

    pub fn fresh() -> Doc {
        let mut doc = Doc {
            head: HEAD.to_string(),
            sections: Vec::new(),
        };
        doc.fill_missing();
        doc
    }

    /// Adds any of the six sections the owner removed, in their usual place.
    fn fill_missing(&mut self) {
        if self.head.is_empty() {
            self.head = HEAD.to_string();
        }
        for (i, s) in Section::ALL.into_iter().enumerate() {
            if self.index(s).is_none() {
                let at = i.min(self.sections.len());
                self.sections
                    .insert(at, (s.title().to_string(), s.default_body().to_string()));
            }
        }
    }

    fn index(&self, s: Section) -> Option<usize> {
        self.sections
            .iter()
            .position(|(t, _)| Section::from_title(t) == Some(s))
    }

    pub fn get(&self, s: Section) -> &str {
        self.index(s).map_or("", |i| self.sections[i].1.as_str())
    }

    fn set(&mut self, s: Section, body: String) {
        if let Some(i) = self.index(s) {
            self.sections[i].1 = body.trim().to_string();
        }
    }

    pub fn render(&self) -> String {
        let mut out = String::from(FRONTMATTER);
        out.push_str(&format!("{}\n", self.head));
        for (title, body) in &self.sections {
            out.push_str(&format!("\n## {title}\n\n{body}\n"));
        }
        out
    }

    /// The note without the parts code rebuilds, so a refresh is not a change.
    fn stable(&self) -> String {
        let mut copy = self.clone();
        for s in Section::ALL.into_iter().filter(|s| s.generated()) {
            copy.set(s, String::new());
        }
        copy.render()
    }
}

fn note_file(vault: &Path) -> PathBuf {
    vault.join(NOTE_PATH)
}

fn history_dir(vault: &Path) -> PathBuf {
    vault.join(HISTORY_DIR)
}

/// The note as it is on disk, or a fresh one.
pub fn load(vault: &Path) -> Doc {
    std::fs::read_to_string(note_file(vault))
        .map(|raw| Doc::parse(&raw))
        .unwrap_or_else(|_| Doc::fresh())
}

/// Snapshot file names, oldest first. The name is `<UTC time>-<who>.md`, so sorting is by time.
fn snapshots(vault: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(history_dir(vault))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".md"))
        .collect();
    names.sort();
    names
}

fn snapshot_name(at: DateTime<Utc>, who: Who) -> String {
    format!("{}-{}.md", at.format("%Y%m%dT%H%M%SZ"), who.word())
}

fn parse_snapshot_name(name: &str) -> Option<(DateTime<Utc>, &str)> {
    let stem = name.strip_suffix(".md")?;
    let (stamp, who) = stem.split_once('-')?;
    let at = chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%dT%H%M%SZ").ok()?;
    Some((at.and_utc(), who))
}

fn write_snapshot(vault: &Path, raw: &str, at: DateTime<Utc>, who: Who) -> Result<()> {
    let dir = history_dir(vault);
    std::fs::create_dir_all(&dir)?;
    // Strictly later than the newest one, so the list stays in the order things happened and two
    // changes in one second keep both.
    let newest = snapshots(vault)
        .last()
        .and_then(|n| parse_snapshot_name(n))
        .map(|(t, _)| t);
    let at = newest.map_or(at, |t| at.max(t + chrono::Duration::seconds(1)));
    hq_core::fs_atomic::write_atomic(&dir.join(snapshot_name(at, who)), raw.as_bytes())?;
    let all = snapshots(vault);
    if all.len() > KEEP_SNAPSHOTS {
        for old in &all[..all.len() - KEEP_SNAPSHOTS] {
            let _ = std::fs::remove_file(dir.join(old));
        }
    }
    Ok(())
}

fn read_snapshot(vault: &Path, name: &str) -> String {
    std::fs::read_to_string(history_dir(vault).join(name)).unwrap_or_default()
}

/// Keeps the text on disk when it is not the text of the newest snapshot, so a change made in
/// the Notes app is in the history under "owner" before HQ's own change lands on top of it.
fn keep_disk_text(vault: &Path, now: DateTime<Utc>) -> Result<()> {
    let Ok(raw) = std::fs::read_to_string(note_file(vault)) else {
        return Ok(());
    };
    let on_disk = Doc::parse(&raw).stable();
    let newest = snapshots(vault).pop();
    let kept = newest
        .as_deref()
        .map(|n| Doc::parse(&read_snapshot(vault, n)).stable());
    if kept.as_deref() == Some(on_disk.as_str()) {
        return Ok(());
    }
    let at = std::fs::metadata(note_file(vault))
        .and_then(|m| m.modified())
        .map(DateTime::<Utc>::from)
        .map_or(now, |t| t.min(now));
    write_snapshot(vault, &raw, at, Who::Owner)
}

/// What changed between two texts, as one short line for the list: the sections that changed
/// and the first line that was added.
fn describe(before: Option<&Doc>, after: &Doc) -> String {
    let Some(before) = before else {
        return "first version".to_string();
    };
    let mut parts = Vec::new();
    for s in Section::ALL.into_iter().filter(|s| !s.generated()) {
        let (old, new) = (before.get(s), after.get(s));
        if old == new {
            continue;
        }
        let added = new
            .lines()
            .find(|l| !l.trim().is_empty() && !old.contains(l));
        let removed = old.lines().filter(|l| !new.contains(l)).count();
        let mut part = format!("\"{}\"", s.title());
        if let Some(line) = added {
            let line: String = line
                .trim()
                .trim_start_matches("- ")
                .chars()
                .take(90)
                .collect();
            part.push_str(&format!(": added {line}"));
        } else if removed > 0 {
            part.push_str(&format!(": {removed} line{} removed", plural(removed)));
        } else {
            part.push_str(": reworded");
        }
        parts.push(part);
    }
    if parts.is_empty() {
        "wording changed".to_string()
    } else {
        parts.join("; ")
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn who_says(word: &str) -> &'static str {
    match word {
        "owner" => "you",
        "hq" => "HQ",
        _ => "HQ (automatic)",
    }
}

/// The newest changes, newest first, one line each.
pub fn recent_changes(vault: &Path, n: usize) -> Vec<String> {
    let names = snapshots(vault);
    let mut lines = Vec::new();
    for (i, name) in names.iter().enumerate().rev().take(n) {
        let Some((at, who)) = parse_snapshot_name(name) else {
            continue;
        };
        let after = Doc::parse(&read_snapshot(vault, name));
        let before = i
            .checked_sub(1)
            .map(|p| Doc::parse(&read_snapshot(vault, &names[p])));
        lines.push(format!(
            "- {}, {}: {}",
            at.format("%Y-%m-%d %H:%M UTC"),
            who_says(who),
            describe(before.as_ref(), &after)
        ));
    }
    lines
}

fn write_note(vault: &Path, doc: &Doc) -> Result<()> {
    let path = note_file(vault);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Written beside the note, flushed and renamed, so a reader never sees half a note and a
    // power cut keeps the old one or the new one.
    hq_core::fs_atomic::write_atomic(&path, doc.render().as_bytes())?;
    Ok(())
}

/// Stores `doc`: keeps what was on disk, keeps the new text (for a change by `who` other than
/// `Auto`), rebuilds "Recent changes" and writes the note. Returns whether the text changed.
fn commit(vault: &Path, mut doc: Doc, who: Who, now: DateTime<Utc>) -> Result<bool> {
    let before = std::fs::read_to_string(note_file(vault)).ok();
    if who == Who::Auto && before.is_none() && snapshots(vault).is_empty() {
        // The first version of the note is HQ's own, not the owner's.
        write_snapshot(vault, &doc.render(), now, Who::Auto)?;
    }
    if who != Who::Auto {
        keep_disk_text(vault, now)?;
        let unchanged = before
            .as_deref()
            .is_some_and(|b| Doc::parse(b).stable() == doc.stable());
        if !unchanged {
            write_snapshot(vault, &doc.render(), now, who)?;
        }
    }
    let recent = recent_changes(vault, RECENT_LINES);
    doc.set(
        Section::Recent,
        if recent.is_empty() {
            Section::Recent.default_body().to_string()
        } else {
            recent.join("\n")
        },
    );
    let text = doc.render();
    if before.as_deref() == Some(text.as_str()) {
        return Ok(false);
    }
    write_note(vault, &doc)?;
    Ok(true)
}

/// Why a learned line is not accepted, or `None`. The line becomes part of a note HQ shows the
/// owner as what it believes, so it is plain words only: no address, markup, code or long
/// token that could be a key.
pub fn learned_refusal(entry: &str) -> Option<String> {
    let text = entry.trim();
    let chars = text.chars().count();
    if chars < LEARNED_MIN_CHARS {
        return Some("too short to be worth keeping: say what was learned in a sentence".into());
    }
    if chars > LEARNED_MAX_CHARS {
        return Some(format!(
            "too long: keep it to one sentence, at most {LEARNED_MAX_CHARS} characters"
        ));
    }
    if text.contains('\n') || text.contains('\r') {
        return Some("one line only".into());
    }
    let lower = text.to_lowercase();
    if lower.contains("http") || lower.contains("www.") || lower.contains("://") {
        return Some("no web addresses: say what was learned, not where it came from".into());
    }
    if text.contains(['`', '<', '>', '[', ']', '|', '{', '}']) || text.starts_with(['#', '-', '*'])
    {
        return Some("plain words only, no markup or code".into());
    }
    if text.split_whitespace().any(|w| {
        w.len() >= 32
            && w.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_+/=".contains(c))
    }) {
        return Some("that contains a long token that could be a secret".into());
    }
    None
}

/// Adds one dated line to "What I've learned". The oldest lines beyond [`MAX_LEARNED`] drop off
/// the note and stay in the history.
pub fn learn(vault: &Path, entry: &str, now: DateTime<Utc>) -> Result<bool> {
    if let Some(why) = learned_refusal(entry) {
        bail!("not added to the identity note: {why}");
    }
    let mut doc = load(vault);
    let line = format!("- {}: {}", now.format("%Y-%m-%d"), entry.trim());
    let current = doc.get(Section::Learned);
    let mut lines: Vec<&str> = current.lines().filter(|l| l.starts_with("- ")).collect();
    let said = entry.trim();
    if lines
        .iter()
        .any(|l| l.split_once(": ").is_some_and(|(_, t)| t == said))
    {
        return Ok(false);
    }
    lines.push(&line);
    let skip = lines.len().saturating_sub(MAX_LEARNED);
    let body = lines[skip..].join("\n");
    doc.set(Section::Learned, body);
    commit(vault, doc, Who::Hq, now)
}

/// Rebuilds the generated sections. `can_do` and `doing` are given by the caller: the first from
/// the capability list, the second from task counts. Both are fixed wording and numbers.
pub fn refresh(
    vault: &Path,
    can_do: &[String],
    doing: &[String],
    now: DateTime<Utc>,
) -> Result<bool> {
    let mut doc = load(vault);
    let list = |lines: &[String], empty: &str| {
        if lines.is_empty() {
            empty.to_string()
        } else {
            lines
                .iter()
                .map(|l| format!("- {l}"))
                .collect::<Vec<_>>()
                .join("\n")
        }
    };
    doc.set(
        Section::CanDo,
        list(
            &can_do[..can_do.len().min(MAX_CAN_DO)],
            "_Nothing is set up to work yet._",
        ),
    );
    doc.set(Section::DoingNow, list(doing, "_Nothing is open._"));
    // An owner edit made since the last change is kept before this one lands.
    commit(vault, doc, Who::Auto, now)
}

/// "What I can do" from the capability list, for what works on this install.
pub fn can_do_lines(config: &hq_core::config::HqConfig) -> Vec<String> {
    use crate::capabilities::{Install, Readiness, catalog, resolve};
    let install = Install::detect(config);
    resolve(catalog(), &install, &|_| true, &Default::default())
        .into_iter()
        .filter(|o| o.readiness == Readiness::Ready)
        .map(|o| o.says)
        .collect()
}

/// "What I'm doing now": counts only, so no task title (which a person or page may have written)
/// can reach the note.
pub fn doing_lines(db: &hq_db::Database) -> Vec<String> {
    use hq_db::tasks::{
        STATUS_BLOCKED, STATUS_IN_PROGRESS, STATUS_READY_FOR_REVIEW, STATUS_TO_DO, TaskFilter,
        count_tasks,
    };
    let count = |status: &str| -> i64 {
        db.with_conn(|c| {
            count_tasks(
                c,
                &TaskFilter {
                    status: Some(status.to_string()),
                    ..TaskFilter::default()
                },
            )
        })
        .unwrap_or(0)
    };
    let mut lines = Vec::new();
    for (status, says) in [
        (STATUS_IN_PROGRESS, "in progress"),
        (
            STATUS_READY_FOR_REVIEW,
            "finished and waiting for you to look",
        ),
        (STATUS_BLOCKED, "blocked"),
        (STATUS_TO_DO, "queued"),
    ] {
        let n = count(status);
        if n > 0 {
            lines.push(format!("{n} task{} {says}", plural(n as usize)));
        }
    }
    lines
}

/// What changed in the last week, for the weekly inbox item, or `None` when nothing did. Reads
/// the history, not the note: it compares the newest snapshot with the one a week ago.
pub fn weekly_changes(vault: &Path, now: DateTime<Utc>) -> Option<String> {
    let week_ago = now - chrono::Duration::days(7);
    let names = snapshots(vault);
    let recent: Vec<&String> = names
        .iter()
        .filter(|n| parse_snapshot_name(n).is_some_and(|(at, _)| at > week_ago))
        .collect();
    let newest = recent.last()?;
    let base_name = names
        .iter()
        .rev()
        .find(|n| parse_snapshot_name(n).is_some_and(|(at, _)| at <= week_ago));
    let base = base_name.map(|n| Doc::parse(&read_snapshot(vault, n)));
    let after = Doc::parse(&read_snapshot(vault, newest));
    let lines = recent_changes(vault, recent.len().min(RECENT_LINES));
    let summary = describe(base.as_ref(), &after);
    Some(format!("{summary}\n\n{}", lines.join("\n")))
}

#[cfg(test)]
mod tests;
