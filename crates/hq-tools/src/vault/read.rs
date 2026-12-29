//! Vault read tools: notes, outlines, sections, context, listings, and batch reads.

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use hq_db::sections::SectionIndex;
use hq_db::sections::state::Marks;
use hq_vault::VaultClient;
use serde_json::{Value, json};
use std::sync::Arc;

use super::{note_to_json, validate_path_in_vault};
use hq_tool_api::registry::HqTool;

/// The most lines `vault_read` returns when the caller names no range.
const DEFAULT_PAGE_LINES: usize = 400;
/// The fewest bytes of note text a page may hold, however many fields the result carries.
const MIN_PAGE_BYTES: usize = 1_500;

/// Other notes with the file name `path` asks for, when nothing is at `path` itself.
fn same_name_elsewhere(vault: &std::path::Path, path: &str) -> Vec<String> {
    if vault.join(path).exists() {
        return Vec::new();
    }
    let name = |p: &str| p.rsplit('/').next().unwrap_or(p).to_lowercase();
    let mut wanted = name(path);
    if !wanted.ends_with(".md") {
        wanted.push_str(".md");
    }
    let walked = hq_vault::walk::walk(vault, false);
    walked
        .notes
        .into_iter()
        .map(|n| n.rel)
        .chain(walked.attachments)
        .filter(|rel| name(rel) == wanted)
        .take(MAX_SAME_NAME)
        .collect()
}

/// Most places named when a missing note's name is found elsewhere.
const MAX_SAME_NAME: usize = 3;

/// Read a single note by relative path with line slicing options.
pub struct VaultReadTool {
    vault: Arc<VaultClient>,
    state: Option<StateOf>,
}

impl VaultReadTool {
    pub fn new(vault: Arc<VaultClient>) -> Self {
        Self { vault, state: None }
    }

    /// Say beside a note what the state lines of the vault say of it.
    pub fn with_state(mut self, db: Arc<Database>) -> Self {
        self.state = Some(StateOf::new(&self.vault, db));
        self
    }
}

/// Reads the state lines from the section index, for tools that hand a note's text out.
#[derive(Clone)]
struct StateOf {
    vault: VaultClient,
    index: SectionIndex,
    db: Arc<Database>,
}

impl StateOf {
    fn new(vault: &VaultClient, db: Arc<Database>) -> Self {
        Self {
            vault: vault.clone(),
            index: SectionIndex::of_vault(vault.vault_path()),
            db,
        }
    }

    /// What is true today of the area a hub note fronts. Empty for any other note.
    fn hub_top(&self, path: &str) -> Option<Value> {
        hq_memory::brief::hub_top(&self.vault, &self.db, path, false, chrono::Utc::now())
            .unwrap_or_else(|e| {
                tracing::warn!("vault_read: live top unreadable: {e:#}");
                None
            })
    }

    /// Empty while there is no index, and when it cannot be read: a read never fails for it.
    fn marks(&self) -> Marks {
        self.db
            .with_conn(|conn| self.index.marks(conn))
            .unwrap_or_else(|e| {
                tracing::warn!("vault_read: state lines unreadable: {e:#}");
                Marks::default()
            })
    }
}

#[async_trait]
impl HqTool for VaultReadTool {
    fn is_read_only(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "vault_read"
    }

    fn checks_arguments(&self) -> bool {
        // The schema lists every argument `execute` reads.
        true
    }

    fn description(&self) -> &str {
        "Read a vault note by path. A long note comes in pages: while `more`, call again from `next_start_line`."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "e.g. Notebooks/Projects/foo.md" },
                "start_line": { "type": "integer", "description": "1-indexed" },
                "end_line": { "type": "integer", "description": "1-indexed" },
                "include_frontmatter": { "type": "boolean", "description": "Include properties (default true)", "default": true },
                "start_col": { "type": "integer", "description": "For a line longer than a page: `next_start_col`" },
                "heading": { "type": "string", "description": "A search hit's section" }
            },
            "required": ["path"]
        })
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let path = args
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let start_line = args
            .get("start_line")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize);
        let end_line = args
            .get("end_line")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize);

        validate_path_in_vault(self.vault.vault_path(), path)?;
        let heading = args
            .get("heading")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|h| !h.is_empty());

        let vault = self.vault.clone();
        let path_owned = path.to_string();
        // One read of the file gives the note and the text the hash is taken from.
        let (note, raw) = tokio::task::spawn_blocking(move || {
            vault.read_note_with_raw(&path_owned).map_err(|e| {
                match same_name_elsewhere(vault.vault_path(), &path_owned) {
                    found if found.is_empty() => {
                        if vault.vault_path().join(&path_owned).exists() {
                            e
                        } else {
                            let folder = path_owned.rsplit_once('/').map_or("", |(f, _)| f);
                            anyhow::anyhow!(
                                "no note at '{path_owned}'. Find it with vault_search, or see what \
                                 is there with vault_list directory='{folder}'."
                            )
                        }
                    }
                    found => anyhow::anyhow!(
                        "no note at '{path_owned}'. It may have moved: a note with that name is \
                         at '{}'.",
                        found.join("', '")
                    ),
                }
            })
        })
        .await??;

        let lines: Vec<&str> = note.content.lines().collect();
        let total_lines = lines.len();
        let start_col = args
            .get("start_col")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or(0);

        // Which lines were asked for. With no range, the first page of a long note. A line to
        // start at wins over a heading, so paging on inside a section works.
        let section = match heading {
            Some(heading) => {
                let outline = self.vault.extract_outline(&note.path)?;
                let found = section_lines(&outline, heading, total_lines);
                Some(found.with_context(|| {
                    let titles: Vec<&str> = outline.iter().map(|h| h.title.as_str()).collect();
                    format!(
                        "no heading '{heading}' in this note. Its headings: {}",
                        titles.join(", ")
                    )
                })?)
            }
            None => None,
        };
        let (start_line, end_line) = match section {
            Some((s, e)) => (
                Some(start_line.map_or(s, |from| from.max(s))),
                Some(end_line.map_or(e, |to| to.min(e))),
            ),
            None => (start_line, end_line),
        };
        let (from, upto, max_lines) = match (start_line, end_line) {
            (Some(s), Some(e)) if s >= 1 && e >= s => (s - 1, e.min(total_lines), usize::MAX),
            (Some(s), None) if s >= 1 => (s - 1, total_lines, usize::MAX),
            (None, Some(e)) => (0, e.min(total_lines), usize::MAX),
            _ => (0, total_lines, DEFAULT_PAGE_LINES),
        };

        let mut out = json!({
            "path": note.path,
            "title": note.title,
            "content": "",
            "tags": note.tags,
            "start_line": from + 1,
            "end_line": from,
            "total_lines": total_lines,
            "modified_at": note.modified_at.to_rfc3339(),
            // Of the whole file, whatever slice was asked for. Send it back as `if_hash` on a
            // write to refuse it if someone changed the note meanwhile.
            "content_hash": hq_db::search::content_hash(&raw),
        });
        // The whole note is judged, whatever slice was asked for.
        super::attach_freshness(self.vault.vault_path(), &note, &mut out);
        // The properties come with the first page, so a caller that reads, changes and writes sees
        // what the note carries. They count against the page like everything else.
        if from == 0
            && start_col == 0
            && args
                .get("include_frontmatter")
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
            && !note.frontmatter.is_empty()
        {
            out["frontmatter"] = json!(note.frontmatter);
        }
        // A hub shows what is true of its area now, with its first page. It counts against the
        // page too, and is no part of the note or its hash.
        if from == 0
            && start_col == 0
            && let Some(top) = self
                .state
                .as_ref()
                .and_then(|s| s.hub_top(path.trim_start_matches("./")))
        {
            out["live"] = top;
        }

        // What is left of the page after the result's own fields. The gateway cuts the middle out
        // of a result over its limit, and a note read that way has lines missing with nothing to
        // say so; a page that fits says where the next one starts instead.
        let overhead = serde_json::to_string(&out).map(|j| j.len()).unwrap_or(0);
        let budget = hq_core::microcompact::PAGE_BUDGET_BYTES
            .saturating_sub(overhead)
            .max(MIN_PAGE_BYTES);
        let page = take_page(&lines, from, upto, start_col, max_lines, budget);

        out["content"] = json!(page.text);
        out["end_line"] = json!(page.end);
        if let Some(next) = page.next_line {
            out["more"] = json!(true);
            out["next_start_line"] = json!(next);
            if let Some(col) = page.next_col {
                // A line longer than a page: where in it the next page starts.
                out["next_start_col"] = json!(col);
            }
        }
        if let Some(state) = self
            .state
            .as_ref()
            .and_then(|s| s.marks().about(path.trim_start_matches("./")))
        {
            out["state"] = state;
        }
        Ok(out)
    }
}

/// The first and last line of the section called `heading`, the headings under it included.
/// `heading` may be the path a search gives, `Outer > Inner`.
fn section_lines(
    outline: &[hq_vault::NoteHeading],
    heading: &str,
    total: usize,
) -> Option<(usize, usize)> {
    let asked: Vec<String> = heading
        .split(" > ")
        .map(|t| t.trim().trim_start_matches('#').trim().to_lowercase())
        .collect();
    let mut above: Vec<(usize, String)> = Vec::new();
    for (at, h) in outline.iter().enumerate() {
        above.retain(|(level, _)| *level < h.level);
        above.push((h.level, h.title.to_lowercase()));
        let titles: Vec<&String> = above.iter().map(|(_, t)| t).collect();
        let matches = asked.len() <= titles.len()
            && asked
                .iter()
                .rev()
                .zip(titles.iter().rev())
                .all(|(a, t)| a == *t);
        if matches {
            let end = outline[at + 1..]
                .iter()
                .find(|next| next.level <= h.level)
                .map_or(total, |next| next.start_line - 1);
            return Some((h.start_line, end));
        }
    }
    None
}

/// One page of a note's lines.
struct Page {
    text: String,
    /// The last line the page touches, 1-indexed (`from` when it holds nothing).
    end: usize,
    /// Where the next page starts, when this one stopped before the end of what was asked for.
    next_line: Option<usize>,
    /// Set when the page stopped inside a line: the character to go on from.
    next_col: Option<usize>,
}

/// The bytes `text` takes inside a JSON string.
fn json_len(text: &str) -> usize {
    serde_json::to_string(text)
        .map(|j| j.len() - 2)
        .unwrap_or(text.len())
}

/// Lines `from..upto` (0-indexed) joined with newlines, as many as fit in `budget` bytes of JSON
/// and in `max_lines`, always at least one line when there is one. A first line too long for the
/// budget is cut, and `next_col` says where its rest starts.
fn take_page(
    lines: &[&str],
    from: usize,
    upto: usize,
    start_col: usize,
    max_lines: usize,
    budget: usize,
) -> Page {
    let mut text = String::new();
    let mut used = 0usize;
    let mut taken = 0usize;
    let mut i = from;
    while i < upto && taken < max_lines {
        let whole = lines[i];
        let line: std::borrow::Cow<str> = if taken == 0 && start_col > 0 {
            whole.chars().skip(start_col).collect::<String>().into()
        } else {
            whole.into()
        };
        // The newline that joins it to the line before is two bytes in JSON.
        let cost = json_len(&line) + if taken > 0 { 2 } else { 0 };
        if taken > 0 && used + cost > budget {
            break;
        }
        if taken == 0 && cost > budget {
            // Longer than a page by itself: take what fits of it.
            let mut part = String::new();
            let mut part_len = 0usize;
            let mut chars = 0usize;
            for c in line.chars() {
                let n = json_len(c.encode_utf8(&mut [0; 4]));
                if part_len + n > budget {
                    break;
                }
                part.push(c);
                part_len += n;
                chars += 1;
            }
            return Page {
                text: part,
                end: i + 1,
                next_line: Some(i + 1),
                next_col: Some(if taken == 0 { start_col } else { 0 } + chars),
            };
        }
        if taken > 0 {
            text.push('\n');
        }
        text.push_str(&line);
        used += cost;
        taken += 1;
        i += 1;
    }
    Page {
        text,
        end: from + taken,
        next_line: (i < upto).then_some(i + 1),
        next_col: None,
    }
}

// ─── VaultOutlineTool ───────────────────────────────────────────

/// Extract structured heading outline (Table of Contents) from a note. Extremely token-efficient.
pub struct VaultOutlineTool {
    vault: Arc<VaultClient>,
}

impl VaultOutlineTool {
    pub fn new(vault: Arc<VaultClient>) -> Self {
        Self { vault }
    }
}

#[async_trait]
impl HqTool for VaultOutlineTool {
    fn is_read_only(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "vault_outline"
    }

    fn description(&self) -> &str {
        "Extract markdown heading outline (Table of Contents) from a note. Extremely token-efficient for inspecting large notes."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Relative note path" }
            },
            "required": ["path"]
        })
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let path = args
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        validate_path_in_vault(self.vault.vault_path(), path)?;

        let vault = self.vault.clone();
        let path_owned = path.to_string();
        let (title, outline) =
            tokio::task::spawn_blocking(move || -> Result<(String, Vec<hq_vault::NoteHeading>)> {
                let note = vault.read_note(&path_owned)?;
                let outline = vault.extract_outline(&path_owned)?;
                Ok((note.title, outline))
            })
            .await??;

        Ok(json!({
            "path": path,
            "title": title,
            "headings": outline,
            "count": outline.len()
        }))
    }
}

// ─── VaultReadSectionTool ───────────────────────────────────────

/// Read a specific section by heading title.
pub struct VaultReadSectionTool {
    vault: Arc<VaultClient>,
}

impl VaultReadSectionTool {
    pub fn new(vault: Arc<VaultClient>) -> Self {
        Self { vault }
    }
}

#[async_trait]
impl HqTool for VaultReadSectionTool {
    fn is_read_only(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "vault_read_section"
    }

    fn description(&self) -> &str {
        "Read only the content under a targeted section heading. Avoids reading the whole file."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Relative note path" },
                "heading": { "type": "string", "description": "Heading title (e.g. 'Key Decisions' or '## Key Decisions')" }
            },
            "required": ["path", "heading"]
        })
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let path = args
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let heading = args
            .get("heading")
            .and_then(|v| v.as_str())
            .unwrap_or_default();

        validate_path_in_vault(self.vault.vault_path(), path)?;

        let vault = self.vault.clone();
        let path_owned = path.to_string();
        let heading_owned = heading.to_string();

        let section =
            tokio::task::spawn_blocking(move || -> Result<Option<hq_vault::NoteSection>> {
                vault.read_section(&path_owned, &heading_owned)
            })
            .await??;

        match section {
            Some(sec) => {
                let mut out = json!({
                    "found": true,
                    "path": path,
                    "heading": sec.heading,
                    "level": sec.level,
                    "start_line": sec.start_line,
                    "end_line": sec.end_line,
                    "content": sec.content,
                });
                // The text stops at the next heading, so say what is below it.
                if !sec.subsections.is_empty() {
                    out["subsections_not_included"] = json!(sec.subsections);
                }
                Ok(out)
            }
            None => Ok(json!({
                "found": false,
                "path": path,
                "heading": heading,
                "message": format!(
                    "Heading '{heading}' not found in note. List its headings with `vault_outline`."
                )
            })),
        }
    }
}

// ─── VaultContextTool ───────────────────────────────────────────

/// Read the four system context files: SOUL, MEMORY, PREFERENCES, HEARTBEAT.
pub struct VaultContextTool {
    vault: Arc<VaultClient>,
}

impl VaultContextTool {
    pub fn new(vault: Arc<VaultClient>) -> Self {
        Self { vault }
    }
}

#[async_trait]
impl HqTool for VaultContextTool {
    fn is_read_only(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "vault_context"
    }

    fn description(&self) -> &str {
        "Read system context files (SOUL.md, MEMORY.md, PREFERENCES.md, HEARTBEAT.md) from the vault _system/ directory."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {},
            "required": []
        })
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, _args: Value) -> Result<Value> {
        let vault = self.vault.clone();
        let ctx = tokio::task::spawn_blocking(move || -> Result<Value> {
            let read = |name: &str| -> String {
                vault.read_note(name).map(|n| n.content).unwrap_or_default()
            };
            Ok(json!({
                "soul": read("_system/SOUL.md"),
                "memory": read("_system/MEMORY.md"),
                "preferences": read("_system/PREFERENCES.md"),
                "heartbeat": read("_system/HEARTBEAT.md"),
                // Where each one is, so a part cut to fit a reply can be read in full.
                "files": {
                    "soul": "_system/SOUL.md",
                    "memory": "_system/MEMORY.md",
                    "preferences": "_system/PREFERENCES.md",
                    "heartbeat": "_system/HEARTBEAT.md",
                },
            }))
        })
        .await??;
        Ok(ctx)
    }
}

// ─── VaultListTool ──────────────────────────────────────────────

/// Paths in one page of `vault_list`, and the most a call may ask for.
const LIST_PAGE: usize = 100;
const LIST_PAGE_MAX: usize = 500;

/// List markdown files in a vault directory.
pub struct VaultListTool {
    vault: Arc<VaultClient>,
}

impl VaultListTool {
    pub fn new(vault: Arc<VaultClient>) -> Self {
        Self { vault }
    }
}

#[async_trait]
impl HqTool for VaultListTool {
    fn is_read_only(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "vault_list"
    }

    fn description(&self) -> &str {
        "List the notes in a vault directory, and the folders inside it. Optionally recurse into \
         subdirectories."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "directory": { "type": "string", "description": "Relative directory to list (default: root)", "default": "" },
                "recursive": { "type": "boolean", "description": "Recurse into subdirectories", "default": false },
                "offset": { "type": "integer" },
                "limit": { "type": "integer", "description": "Default 100" }
            },
            "required": []
        })
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        // `path` and `folder` are what callers try first, having just used vault_read.
        let dir = ["directory", "path", "folder"]
            .iter()
            .find_map(|key| args.get(*key).and_then(|v| v.as_str()))
            .unwrap_or("")
            .trim_end_matches('/');
        let recursive = args
            .get("recursive")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        validate_path_in_vault(self.vault.vault_path(), dir)?;
        let number = |key: &str| args.get(key).and_then(Value::as_u64).map(|n| n as usize);
        let offset = number("offset").unwrap_or(0);
        let limit = number("limit").unwrap_or(LIST_PAGE).clamp(1, LIST_PAGE_MAX);

        let vault = self.vault.clone();
        let dir_owned = dir.to_string();
        let out = tokio::task::spawn_blocking(move || -> Result<Value> {
            let here = vault.vault_path().join(&dir_owned);
            // An empty list for a folder that is not there reads as "no notes", so say which.
            if !here.is_dir() {
                return Ok(json!({
                    "paths": [],
                    "count": 0,
                    "note": format!(
                        "There is no folder at '{dir_owned}'. vault_list with no directory shows the top folders."
                    ),
                }));
            }
            let (mut paths, folders) = if recursive {
                (vault.list_notes_recursive(&dir_owned)?, Vec::new())
            } else {
                (vault.list_notes(&dir_owned)?, folders_in(&here, &dir_owned)?)
            };
            paths.sort();
            let total = paths.len();
            let page: Vec<String> = paths.into_iter().skip(offset).take(limit).collect();
            let has_more = offset + page.len() < total;
            let mut out = json!({
                "paths": page,
                "count": page.len(),
                "total": total,
                "offset": offset,
                "has_more": has_more,
            });
            if has_more {
                out["next_offset"] = json!(offset + page.len());
            }
            // Once, with the first page.
            if !folders.is_empty() && offset == 0 {
                out["folders"] = json!(folders);
            }
            Ok(out)
        })
        .await??;
        Ok(out)
    }
}

/// The folders directly inside `here`, as vault paths. Hidden folders, `_data` and the trash are
/// left out, as in a recursive listing, and symlinks are not followed.
fn folders_in(here: &std::path::Path, dir: &str) -> Result<Vec<String>> {
    let mut folders = Vec::new();
    for entry in std::fs::read_dir(here)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type()?.is_dir()
            || name.starts_with('.')
            || name == "_data"
            || name == "_trash"
        {
            continue;
        }
        folders.push(if dir.is_empty() {
            name
        } else {
            format!("{dir}/{name}")
        });
    }
    folders.sort();
    Ok(folders)
}

// ─── VaultBatchReadTool ─────────────────────────────────────────

/// Read up to 20 notes at once.
pub struct VaultBatchReadTool {
    vault: Arc<VaultClient>,
    state: Option<StateOf>,
}

impl VaultBatchReadTool {
    pub fn new(vault: Arc<VaultClient>) -> Self {
        Self { vault, state: None }
    }

    /// As [`VaultReadTool::with_state`].
    pub fn with_state(mut self, db: Arc<Database>) -> Self {
        self.state = Some(StateOf::new(&self.vault, db));
        self
    }
}

#[async_trait]
impl HqTool for VaultBatchReadTool {
    fn is_read_only(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "vault_batch_read"
    }

    fn description(&self) -> &str {
        "Read up to 20 vault notes at once. Returns an array of notes (or errors for missing paths)."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "paths": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Array of relative paths (max 20)",
                    "maxItems": 20
                }
            },
            "required": ["paths"]
        })
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let paths: Vec<String> = args
            .get("paths")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();

        if paths.len() > 20 {
            bail!("batch_read limited to 20 paths, got {}", paths.len());
        }

        for p in &paths {
            validate_path_in_vault(self.vault.vault_path(), p)?;
        }

        let vault = self.vault.clone();
        let state = self.state.clone();
        let results = tokio::task::spawn_blocking(move || -> Vec<Value> {
            let marks = state.map(|s| s.marks()).unwrap_or_default();
            paths
                .iter()
                .map(|p| match vault.read_note(p) {
                    Ok(note) => {
                        let mut out = note_to_json(vault.vault_path(), &note);
                        if let Some(said) = marks.about(p.trim_start_matches("./")) {
                            out["state"] = said;
                        }
                        out
                    }
                    Err(e) => json!({ "path": p, "error": e.to_string() }),
                })
                .collect()
        })
        .await?;

        Ok(json!({ "notes": results, "count": results.len() }))
    }
}

#[cfg(test)]
mod freshness_tests {
    use super::*;

    fn vault_with(files: &[(&str, &str)]) -> (tempfile::TempDir, Arc<VaultClient>) {
        let dir = tempfile::tempdir().unwrap();
        for (rel, text) in files {
            let path = dir.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
        (dir, vault)
    }

    #[tokio::test]
    async fn reading_a_note_with_a_superseded_banner_says_so_and_keeps_its_text() {
        let (_dir, vault) = vault_with(&[
            (
                "Notebooks/Notes/old-setup.md",
                "# Setup\n\nUse the first account.\n\n> **Superseded 2026-11-01:** see [[New Setup]].\n",
            ),
            ("Notebooks/Notes/plain.md", "# Plain\n\nNothing odd."),
        ]);
        let tool = VaultReadTool::new(vault.clone());
        let out = tool
            .execute(
                json!({"path": "Notebooks/Notes/old-setup.md", "start_line": 1, "end_line": 2}),
            )
            .await
            .unwrap();
        // The note is judged whole even when only two lines were asked for.
        assert_eq!(out["freshness"]["flags"], json!(["superseded"]));
        assert!(
            out["freshness"]["says"]
                .as_str()
                .unwrap()
                .contains("New Setup")
        );
        assert!(!out["content"].as_str().unwrap().contains("Superseded"));

        let plain = tool
            .execute(json!({"path": "Notebooks/Notes/plain.md"}))
            .await
            .unwrap();
        assert!(
            plain.get("freshness").is_none(),
            "an ordinary note carries no mark"
        );
    }

    #[tokio::test]
    async fn a_batch_read_marks_only_the_notes_that_need_it() {
        let (_dir, vault) = vault_with(&[
            ("Notebooks/Audits/audit-2026-01-05.md", "# Audit one"),
            ("Notebooks/Audits/audit-2026-02-09.md", "# Audit two"),
            ("Notebooks/Audits/plain.md", "# Plain"),
        ]);
        let tool = VaultBatchReadTool::new(vault);
        let out = tool
            .execute(json!({"paths": [
                "Notebooks/Audits/audit-2026-01-05.md",
                "Notebooks/Audits/audit-2026-02-09.md",
                "Notebooks/Audits/plain.md",
                "Notebooks/Audits/missing.md"
            ]}))
            .await
            .unwrap();
        let notes = out["notes"].as_array().unwrap();
        let flags = |i: usize| notes[i]["freshness"]["flags"].clone();
        assert!(
            flags(0)
                .as_array()
                .unwrap()
                .contains(&json!("newer_in_series"))
        );
        // The later audit is not replaced by the earlier one.
        assert!(
            notes[1]["freshness"]["flags"]
                .as_array()
                .is_none_or(|f| !f.contains(&json!("newer_in_series")))
        );
        assert!(notes[2].get("freshness").is_none());
        assert!(notes[3].get("error").is_some());
    }
}
