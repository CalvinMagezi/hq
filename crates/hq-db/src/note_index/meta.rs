//! What a note's front matter and first lines say, read the one way every list uses.
//!
//! The note index stores this at write time, and the web walk that still serves a vault the
//! index has not covered yet calls the same function, so the two can never describe a note
//! differently. Nothing here touches the disk.

use chrono::{DateTime, Utc};
use hq_core::frontmatter_utils::split_frontmatter;
use hq_vault::frontmatter::yaml_tags;
use serde_json::{Map, Value, json};

/// Folders inside `Notebooks` that hold HQ's own bookkeeping, not notes the owner reads. A note
/// below one is indexed (search covers it) but never listed.
pub const UNLISTED_DIRS: &[&str] = &[
    "_data",
    "_embeddings",
    "_archive",
    "_attachments",
    "_media",
    "_metrics",
    "_agent-sessions",
    "_history",
    "_events",
    "_browser",
    "node_modules",
];

/// Characters of a note's body kept as its preview.
pub const PREVIEW_CHARS: usize = 150;
/// Bytes from the start of a note read for its front matter and preview.
pub const HEAD_BYTES: usize = 4096;
/// Most bytes of a note read to find its front matter and tags.
pub const FRONT_MATTER_CAP: usize = 64 * 1024;
/// Deepest `[` / `{` nesting a front matter may have before it is not parsed.
const FRONT_MATTER_MAX_DEPTH: usize = 8;

/// Whether `rel` (vault-relative, `/` separated) sits under a folder the lists skip.
pub fn is_unlisted(rel: &str) -> bool {
    let mut parts = rel.split('/');
    parts.next_back(); // the file name
    parts.any(|p| UNLISTED_DIRS.contains(&p))
}

/// Whether front matter is safe to hand to the YAML parser: small, shallow, and without
/// anchors or aliases, which can expand a few hundred bytes into gigabytes.
pub fn front_matter_is_plain(text: &str) -> bool {
    if text.len() > FRONT_MATTER_CAP {
        return false;
    }
    let (mut depth, mut deepest) = (0usize, 0usize);
    for c in text.chars() {
        match c {
            '[' | '{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest <= FRONT_MATTER_MAX_DEPTH
        && !text
            .split(|c: char| c.is_whitespace() || matches!(c, ',' | '[' | ']' | '{' | '}' | ':'))
            .any(|token| token.starts_with('&') || token.starts_with('*'))
}

/// The front matter as a mapping; empty when it is missing, too big, anchored or not YAML.
pub fn parse_front_matter(text: Option<&str>) -> serde_yaml::Mapping {
    text.filter(|t| front_matter_is_plain(t))
        .and_then(|t| serde_yaml::from_str(t).ok())
        .unwrap_or_default()
}

pub fn yaml_str(fm: &serde_yaml::Mapping, key: &str) -> Option<String> {
    fm.get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn yaml_true(fm: &serde_yaml::Mapping, key: &str) -> bool {
    hq_vault::frontmatter::is_yes(fm.get(key))
}

pub fn yaml_str_list(fm: &serde_yaml::Mapping, key: &str) -> Vec<String> {
    match fm.get(key) {
        Some(serde_yaml::Value::Sequence(items)) => items
            .iter()
            .filter_map(|v| match v {
                serde_yaml::Value::String(s) => Some(s.clone()),
                serde_yaml::Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect(),
        _ => yaml_str(fm, key).into_iter().collect(),
    }
}

/// The one reading of a note's `tags`, from the start of its text (at most
/// [`FRONT_MATTER_CAP`] bytes of it are looked at by callers).
pub fn tags_of_text(text: &str) -> Vec<String> {
    yaml_tags(parse_front_matter(split_frontmatter(text).0).get("tags"))
}

/// Body text for a preview: drops headings, fenced code and `[[wikilinks]]`.
pub fn preview_text(body: &str) -> String {
    let mut in_fence = false;
    let mut kept = String::new();
    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || line.trim_start().starts_with('#') {
            continue;
        }
        kept.push_str(line);
        kept.push('\n');
    }
    let mut out = String::new();
    let mut rest = kept.as_str();
    while let Some(start) = rest.find("[[") {
        out.push_str(&rest[..start]);
        rest = match rest[start..].find("]]") {
            Some(end) => &rest[start + end + 2..],
            // Never closed, so not a link: keep the text.
            None => {
                out.push_str(&rest[start..]);
                ""
            }
        };
    }
    out.push_str(rest);
    out.trim().chars().take(PREVIEW_CHARS).collect()
}

/// What a list shows and filters on for one note.
#[derive(Debug, Clone)]
pub struct NoteFields {
    /// The note's list JSON without `mtime`, which the caller knows better than the text does.
    pub value: Map<String, Value>,
    pub title: String,
    pub note_type: Option<String>,
    pub status: Option<String>,
    pub visibility: Option<String>,
    pub decision_needed: bool,
    pub pinned: bool,
}

impl NoteFields {
    /// The note's list JSON with its modification time.
    pub fn value_at(&self, mtime: DateTime<Utc>) -> Value {
        let mut value = self.value.clone();
        value.insert("mtime".into(), json!(mtime.to_rfc3339()));
        Value::Object(value)
    }
}

/// Read a note's fields from the first [`HEAD_BYTES`] of its text. A front matter longer than
/// the head is parsed from the whole text, through `whole_tags`, for its tags only.
pub fn fields_from_head(
    rel: &str,
    size: u64,
    head: &str,
    whole_tags: impl FnOnce() -> Vec<String>,
) -> NoteFields {
    let (fm_text, body) = split_frontmatter(head);
    let fm = parse_front_matter(fm_text);
    let tags = if fm_text.is_none() && head.starts_with("---") {
        whole_tags()
    } else {
        yaml_tags(fm.get("tags"))
    };
    let status = yaml_str(&fm, "status").map(|s| s.to_lowercase());
    let decision_needed = yaml_true(&fm, "decision_needed");
    let pinned = yaml_true(&fm, "pinned");
    let note_type = yaml_str(&fm, "type");
    let visibility = yaml_str(&fm, "visibility");
    let title = yaml_str(&fm, "title").unwrap_or_else(|| {
        std::path::Path::new(rel)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default()
    });
    let value = json!({
        "path": rel,
        "title": title,
        "preview": preview_text(body),
        "tags": tags,
        "size": size,
        "type": note_type,
        "status": status,
        "domain": yaml_str(&fm, "domain"),
        "primaryAgent": yaml_str(&fm, "primary_agent"),
        "secondaryAgents": yaml_str_list(&fm, "secondary_agents"),
        "createdBy": yaml_str(&fm, "created_by"),
        "updatedBy": yaml_str(&fm, "updated_by"),
        "project": yaml_str(&fm, "project"),
        "visibility": visibility,
        "decisionNeeded": decision_needed,
        "pinned": pinned,
    });
    let Value::Object(value) = value else {
        unreachable!("json! of an object is an object")
    };
    NoteFields {
        value,
        title,
        note_type,
        status,
        visibility,
        decision_needed,
        pinned,
    }
}

/// [`fields_from_head`] for a whole note held in memory: the head is its first [`HEAD_BYTES`]
/// bytes (cut where the file read would cut them), and tags past the head come from the text.
pub fn fields_from_text(rel: &str, raw: &str) -> NoteFields {
    let head = String::from_utf8_lossy(&raw.as_bytes()[..raw.len().min(HEAD_BYTES)]).into_owned();
    fields_from_head(rel, raw.len() as u64, &head, || {
        let cut = &raw.as_bytes()[..raw.len().min(FRONT_MATTER_CAP + 1)];
        tags_of_text(&String::from_utf8_lossy(cut))
    })
}
