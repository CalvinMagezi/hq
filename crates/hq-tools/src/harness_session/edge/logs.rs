//! Bounded in-memory activity log ring buffer for native `hq-edge` sessions.
//!
//! `hq-edge` has no host PTY pane, so `harness_session_logs` (both plain tail and `since` cursor
//! reads) reads from here while the session runs, and from the persisted `last_snapshot` after a
//! process restart.

use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};

/// Maximum activity lines retained per session in memory.
pub const MAX_LINES: usize = 500;
/// Maximum sessions retained in the in-memory table before evicting the oldest.
const MAX_SESSIONS: usize = 128;
/// Maximum characters kept in one formatted activity line.
const MAX_LINE_CHARS: usize = 240;
/// Maximum touched file paths tracked per session.
const MAX_FILES_TOUCHED: usize = 100;

#[derive(Default)]
struct SessionLog {
    base_seq: u64,
    entries: VecDeque<String>,
    files_touched: Vec<String>,
    touch_order: u64,
}

impl SessionLog {
    fn next_seq(&self) -> u64 {
        self.base_seq + self.entries.len() as u64
    }

    fn push(&mut self, line: String, order: u64) {
        if self.entries.len() >= MAX_LINES {
            self.entries.pop_front();
            self.base_seq += 1;
        }
        self.entries.push_back(line);
        self.touch_order = order;
    }

    fn record_file(&mut self, path: &str) {
        let clean = path.trim();
        if clean.is_empty()
            || self.files_touched.len() >= MAX_FILES_TOUCHED
            || self.files_touched.iter().any(|p| p == clean)
        {
            return;
        }
        self.files_touched.push(clean.to_string());
    }
}

#[derive(Default)]
struct Store {
    sessions: HashMap<String, SessionLog>,
    clock: u64,
}

impl Store {
    fn entry_mut(&mut self, session_id: &str) -> &mut SessionLog {
        self.clock += 1;
        let now = self.clock;
        if !self.sessions.contains_key(session_id)
            && self.sessions.len() >= MAX_SESSIONS
            && let Some(oldest) = self
                .sessions
                .iter()
                .min_by_key(|(_, v)| v.touch_order)
                .map(|(k, _)| k.clone())
        {
            self.sessions.remove(&oldest);
        }
        let log = self.sessions.entry(session_id.to_string()).or_default();
        log.touch_order = now;
        log
    }
}

static LOGS: LazyLock<Mutex<Store>> = LazyLock::new(Default::default);

fn store() -> std::sync::MutexGuard<'static, Store> {
    LOGS.lock().unwrap_or_else(|e| e.into_inner())
}

fn compact_line(message: &str) -> String {
    let single: String = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let clipped: String = single.chars().take(MAX_LINE_CHARS).collect();
    let ts = chrono::Utc::now().format("%H:%M:%S");
    format!("[{ts}] {clipped}")
}

/// Appends one compact, timestamped activity line to `session_id`'s ring buffer.
pub fn append(session_id: &str, message: &str) {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return;
    }
    let line = compact_line(trimmed);
    let mut s = store();
    let order = s.clock + 1;
    s.entry_mut(session_id).push(line, order);
}

/// Appends a compact tool-call line (never file contents) and tracks edited/written file paths.
pub fn append_tool_call(session_id: &str, tool_name: &str, arguments: &Value) {
    let path = arguments
        .get("path")
        .or_else(|| arguments.get("file_path"))
        .or_else(|| arguments.get("target_file"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let pattern = arguments
        .get("pattern")
        .or_else(|| arguments.get("query"))
        .or_else(|| arguments.get("glob"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let detail = match (tool_name, path, pattern) {
        (_, Some(p), Some(q)) => format!("tool {tool_name} {q:?} in {p}"),
        (_, Some(p), None) => format!("tool {tool_name} {p}"),
        (_, None, Some(q)) => format!("tool {tool_name} {q:?}"),
        _ => format!("tool {tool_name}"),
    };
    let line = compact_line(&detail);
    let is_write = matches!(
        tool_name,
        "edit_file" | "write_file" | "delete_file" | "apply_patch"
    );
    let mut s = store();
    let order = s.clock + 1;
    let log = s.entry_mut(session_id);
    log.push(line, order);
    if is_write && let Some(p) = path {
        log.record_file(p);
    }
}

/// Records file paths touched by this session (for example, files pushed by `github_write`).
pub fn record_files_touched(session_id: &str, files: &[String]) {
    if files.is_empty() {
        return;
    }
    let mut s = store();
    let log = s.entry_mut(session_id);
    for f in files {
        log.record_file(f);
    }
}

/// Returns the deduplicated list of file paths touched by this session.
pub fn files_touched(session_id: &str) -> Vec<String> {
    store()
        .sessions
        .get(session_id)
        .map(|l| l.files_touched.clone())
        .unwrap_or_default()
}

/// Returns the trailing `max_lines` activity lines for `session_id`.
pub fn tail(session_id: &str, max_lines: usize) -> Vec<String> {
    let s = store();
    let Some(log) = s.sessions.get(session_id) else {
        return Vec::new();
    };
    let len = log.entries.len();
    let skip = len.saturating_sub(max_lines);
    log.entries.iter().skip(skip).cloned().collect()
}

/// All buffered lines joined with newlines, for persisting into `last_snapshot`.
pub fn snapshot_text(session_id: &str) -> String {
    let s = store();
    let Some(log) = s.sessions.get(session_id) else {
        return String::new();
    };
    log.entries.iter().cloned().collect::<Vec<_>>().join("\n")
}

/// Result of a cursor-based `since` read from the activity ring buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SinceRead {
    pub lines: Vec<String>,
    pub screen: String,
    pub next: String,
    pub skipped: usize,
    pub reset: bool,
}

/// Reads new activity lines since `cursor` (`None` starts a cursor from the current buffer).
pub fn since(session_id: &str, cursor: Option<&str>, max_lines: usize) -> SinceRead {
    let s = store();
    let Some(log) = s.sessions.get(session_id) else {
        return SinceRead {
            lines: Vec::new(),
            screen: String::new(),
            next: "0".to_string(),
            skipped: 0,
            reset: cursor.is_some(),
        };
    };
    let next_seq = log.next_seq();
    let screen = log.entries.back().cloned().unwrap_or_default();
    let (start_idx, reset) = match cursor {
        None => (0, false),
        Some(raw) => match raw.parse::<u64>() {
            Ok(seq) if seq >= log.base_seq && seq <= next_seq => {
                ((seq - log.base_seq) as usize, false)
            }
            _ => (0, true),
        },
    };
    let available = log.entries.len().saturating_sub(start_idx);
    let skipped = available.saturating_sub(max_lines);
    let lines = log
        .entries
        .iter()
        .skip(start_idx + skipped)
        .cloned()
        .collect();
    SinceRead {
        lines,
        screen,
        next: next_seq.to_string(),
        skipped,
        reset,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ring_buffer_cursor_and_overflow_reset() {
        let id = format!("hs-edge-log-test-{}", uuid::Uuid::new_v4());
        append(&id, "phase -> cloning");
        append(&id, "phase -> editing");

        let first = since(&id, None, 50);
        assert_eq!(first.lines.len(), 2);
        assert!(!first.reset);
        assert_eq!(first.skipped, 0);
        assert_eq!(first.next, "2");
        assert!(first.lines[0].contains("phase -> cloning"));
        assert!(first.lines[1].contains("phase -> editing"));

        // Polling with current cursor returns no new lines.
        let idle = since(&id, Some(&first.next), 50);
        assert!(idle.lines.is_empty());
        assert!(!idle.reset);
        assert_eq!(idle.next, "2");

        // Appending another line returns only that line.
        append(&id, "phase -> publishing");
        let delta = since(&id, Some(&first.next), 50);
        assert_eq!(delta.lines.len(), 1);
        assert!(delta.lines[0].contains("phase -> publishing"));
        assert_eq!(delta.next, "3");

        // Overflowing past MAX_LINES evicts old entries and marks the old cursor as reset.
        for i in 0..(MAX_LINES + 10) {
            append(&id, &format!("tick {i}"));
        }
        let overflow = since(&id, Some(&first.next), 10);
        assert!(overflow.reset);
        assert_eq!(overflow.lines.len(), 10);
        assert_eq!(overflow.skipped, MAX_LINES - 10);
        assert!(
            overflow
                .lines
                .last()
                .unwrap()
                .contains(&format!("tick {}", MAX_LINES + 9))
        );
    }

    #[test]
    fn tool_call_logging_is_compact_tracks_writes_and_never_leaks_file_contents() {
        let id = format!("hs-edge-tool-test-{}", uuid::Uuid::new_v4());
        append_tool_call(&id, "read_file", &json!({ "path": "src/lib.rs" }));
        append_tool_call(
            &id,
            "grep",
            &json!({ "pattern": "fn main", "path": "src/" }),
        );
        append_tool_call(
            &id,
            "edit_file",
            &json!({ "path": "src/lib.rs", "old_text": "SECRET_TOKEN", "new_text": "OTHER_SECRET" }),
        );
        append_tool_call(
            &id,
            "write_file",
            &json!({ "file_path": "src/new.rs", "content": "SUPER_SECRET_BODY" }),
        );

        let lines = tail(&id, 10);
        assert_eq!(lines.len(), 4);
        assert!(lines[0].contains("tool read_file src/lib.rs"));
        assert!(lines[1].contains("tool grep \"fn main\" in src/"));
        assert!(lines[2].contains("tool edit_file src/lib.rs"));
        assert!(lines[3].contains("tool write_file src/new.rs"));
        for l in &lines {
            assert!(!l.contains("SECRET_TOKEN"));
            assert!(!l.contains("SUPER_SECRET_BODY"));
        }
        assert_eq!(files_touched(&id), vec!["src/lib.rs", "src/new.rs"]);
    }
}
