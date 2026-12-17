//! Local harness token/cost usage delta scanner for `hq-host`.
//!
//! Reads the JSONL session logs that local coding agents already write (Claude Code, Codex, Pi,
//! Kimi) from byte-offset cursors supplied by the hub, and returns only numeric usage deltas,
//! model names, working directories, timestamps, and stable ids (never prompt or reply text).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Default maximum events returned in one `host.usage` reply so it fits cleanly in one RPC line.
pub const DEFAULT_USAGE_LIMIT: usize = 500;
/// Hard ceiling on events per `host.usage` reply.
pub const MAX_USAGE_LIMIT: usize = 2_000;
/// How deep to look under a harness's session directory.
const MAX_DEPTH: usize = 5;
/// Maximum characters kept for ids and model names read from untrusted log files.
const MAX_FIELD_CHARS: usize = 128;
/// Header lines scanned at the top of a Codex/Pi rollout when resuming mid-file.
const HEADER_SCAN_LINES: usize = 64;

/// Saved scan position for one local usage file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageCursor {
    pub offset: i64,
    pub mtime: i64,
}

/// One token/cost usage record shipped from `hq-host` to the hub.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageDelta {
    pub harness: String,
    pub source_id: String,
    pub session_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub ts: i64,
    pub model: String,
    pub input_tokens: u32,
    pub output_tokens: u32,
    #[serde(default)]
    pub cache_read_tokens: u32,
    #[serde(default)]
    pub cache_write_tokens: u32,
    #[serde(default)]
    pub reasoning_tokens: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billed_usd: Option<f64>,
}

/// Request parameters for the `host.usage` RPC method.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageRequest {
    #[serde(default)]
    pub cursors: BTreeMap<String, UsageCursor>,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Reply of `host.usage`: newly scanned usage deltas and updated file cursors.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageDeltasReply {
    pub events: Vec<UsageDelta>,
    pub cursors: BTreeMap<String, UsageCursor>,
    #[serde(default)]
    pub has_more: bool,
}

fn u32_at(v: &Value, pointer: &str) -> u32 {
    v.pointer(pointer)
        .and_then(Value::as_u64)
        .map_or(0, |n| n.min(u64::from(u32::MAX)) as u32)
}

fn str_at<'a>(v: &'a Value, pointer: &str) -> Option<&'a str> {
    v.pointer(pointer)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn capped(s: &str) -> String {
    s.chars().take(MAX_FIELD_CHARS).collect()
}

fn parse_ts(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|t| t.timestamp())
        .ok()
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f")
                .ok()
                .map(|t| t.and_utc().timestamp())
        })
}

fn file_signature(path: &Path) -> Option<(i64, i64)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    Some((meta.len() as i64, mtime))
}

fn find_files(root: &Path, want: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, want: &dyn Fn(&Path) -> bool, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                if depth < MAX_DEPTH {
                    walk(&path, depth + 1, want, out);
                }
            } else if kind.is_file() && want(&path) {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, 0, want, &mut out);
    out.sort();
    out
}

fn is_jsonl(p: &Path) -> bool {
    p.extension().is_some_and(|e| e == "jsonl")
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|n| n.to_string_lossy().chars().take(MAX_FIELD_CHARS).collect())
        .unwrap_or_default()
}

fn parse_claude_line(line: &str) -> Option<UsageDelta> {
    let v: Value = serde_json::from_str(line).ok()?;
    if v.get("type")?.as_str()? != "assistant" {
        return None;
    }
    let id = str_at(&v, "/message/id")?;
    let fresh = u32_at(&v, "/message/usage/input_tokens");
    let cache_read = u32_at(&v, "/message/usage/cache_read_input_tokens");
    Some(UsageDelta {
        harness: "claude-code".to_string(),
        source_id: capped(id),
        session_ref: capped(str_at(&v, "/sessionId")?),
        cwd: str_at(&v, "/cwd").map(str::to_string),
        ts: str_at(&v, "/timestamp").and_then(parse_ts)?,
        model: capped(str_at(&v, "/message/model")?),
        input_tokens: fresh.saturating_add(cache_read),
        output_tokens: u32_at(&v, "/message/usage/output_tokens"),
        cache_read_tokens: cache_read,
        cache_write_tokens: u32_at(&v, "/message/usage/cache_creation_input_tokens"),
        reasoning_tokens: 0,
        billed_usd: None,
    })
}

fn keep_largest_per_message(events: Vec<UsageDelta>) -> Vec<UsageDelta> {
    let mut by_id: HashMap<String, UsageDelta> = HashMap::new();
    let mut order = Vec::new();
    for e in events {
        match by_id.get_mut(&e.source_id) {
            Some(kept) if kept.output_tokens >= e.output_tokens => {}
            Some(kept) => *kept = e,
            None => {
                order.push(e.source_id.clone());
                by_id.insert(e.source_id.clone(), e);
            }
        }
    }
    order
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .collect()
}

#[derive(Default)]
struct CodexSession {
    id: String,
    cwd: Option<String>,
    model: String,
}

impl CodexSession {
    fn observe(&mut self, line: &str) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return;
        };
        match v.get("type").and_then(Value::as_str) {
            Some("session_meta") => {
                if let Some(id) = str_at(&v, "/payload/id") {
                    self.id = capped(id);
                }
                self.cwd = str_at(&v, "/payload/cwd").map(str::to_string);
            }
            Some("turn_context") => {
                if let Some(m) = str_at(&v, "/payload/model") {
                    self.model = capped(m);
                }
            }
            _ => {}
        }
    }
}

fn parse_codex_line(line: &str, ordinal: usize, session: &CodexSession) -> Option<UsageDelta> {
    let v: Value = serde_json::from_str(line).ok()?;
    if str_at(&v, "/payload/type")? != "token_count" {
        return None;
    }
    let last = v.pointer("/payload/info/last_token_usage")?;
    Some(UsageDelta {
        harness: "codex".to_string(),
        source_id: format!("{}:{ordinal}", session.id),
        session_ref: session.id.clone(),
        cwd: session.cwd.clone(),
        ts: str_at(&v, "/timestamp").and_then(parse_ts)?,
        model: capped(&session.model),
        input_tokens: u32_at(last, "/input_tokens"),
        output_tokens: u32_at(last, "/output_tokens"),
        cache_read_tokens: u32_at(last, "/cached_input_tokens"),
        cache_write_tokens: 0,
        reasoning_tokens: u32_at(last, "/reasoning_output_tokens"),
        billed_usd: None,
    })
}

#[derive(Default)]
struct PiSession {
    id: String,
    cwd: Option<String>,
}

impl PiSession {
    fn observe(&mut self, line: &str) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return;
        };
        if v.get("type").and_then(Value::as_str) == Some("session") {
            if let Some(id) = str_at(&v, "/id") {
                self.id = capped(id);
            }
            self.cwd = str_at(&v, "/cwd").map(str::to_string);
        }
    }
}

fn parse_pi_line(line: &str, session: &PiSession) -> Option<UsageDelta> {
    let v: Value = serde_json::from_str(line).ok()?;
    if v.get("type")?.as_str()? != "message" || str_at(&v, "/message/role")? != "assistant" {
        return None;
    }
    let usage = v.pointer("/message/usage")?;
    let cache_read = u32_at(usage, "/cacheRead");
    let billed_usd = usage
        .pointer("/cost/total")
        .and_then(Value::as_f64)
        .filter(|c| c.is_finite() && *c > 0.0);
    Some(UsageDelta {
        harness: "pi".to_string(),
        source_id: format!("{}:{}", session.id, str_at(&v, "/id")?),
        session_ref: session.id.clone(),
        cwd: session.cwd.clone(),
        ts: str_at(&v, "/timestamp").and_then(parse_ts)?,
        model: capped(str_at(&v, "/message/model")?),
        input_tokens: u32_at(usage, "/input").saturating_add(cache_read),
        output_tokens: u32_at(usage, "/output"),
        cache_read_tokens: cache_read,
        cache_write_tokens: u32_at(usage, "/cacheWrite"),
        reasoning_tokens: 0,
        billed_usd,
    })
}

fn parse_kimi_line(line: &str, session_ref: &str, ordinal: usize) -> Option<UsageDelta> {
    let v: Value = serde_json::from_str(line).ok()?;
    if str_at(&v, "/message/type")? != "StatusUpdate" {
        return None;
    }
    let usage = v.pointer("/message/payload/token_usage")?;
    let cache_read = u32_at(usage, "/input_cache_read");
    Some(UsageDelta {
        harness: "kimi".to_string(),
        source_id: format!("{session_ref}:{ordinal}"),
        session_ref: session_ref.to_string(),
        cwd: None,
        ts: v.get("timestamp").and_then(Value::as_f64)? as i64,
        model: String::new(),
        input_tokens: u32_at(usage, "/input_other").saturating_add(cache_read),
        output_tokens: u32_at(usage, "/output"),
        cache_read_tokens: cache_read,
        cache_write_tokens: u32_at(usage, "/input_cache_creation"),
        reasoning_tokens: 0,
        billed_usd: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn scan_file_jsonl<S>(
    path: &Path,
    cursors: &BTreeMap<String, UsageCursor>,
    reply: &mut UsageDeltasReply,
    limit: usize,
    dedup_claude: bool,
    state: &mut S,
    mut observe_header: impl FnMut(&mut S, &str),
    mut parse: impl FnMut(&mut S, &str, usize) -> Option<UsageDelta>,
) {
    if reply.events.len() >= limit {
        reply.has_more = true;
        return;
    }
    let Some((size, mtime)) = file_signature(path) else {
        return;
    };
    let key = path.to_string_lossy().into_owned();
    let saved = cursors.get(&key).copied();
    if saved
        == Some(UsageCursor {
            offset: size,
            mtime,
        })
    {
        return;
    }
    let start = match saved {
        Some(c) if c.offset > size || c.offset < 0 => 0,
        Some(c) => c.offset,
        None => 0,
    };
    let Ok(mut file) = File::open(path) else {
        return;
    };
    // When resuming mid-file, read the leading header lines so session metadata (id/cwd/model)
    // is available for subsequent records.
    if start > 0 {
        let mut header_reader = BufReader::new(&file);
        let mut hbuf = Vec::new();
        for _ in 0..HEADER_SCAN_LINES {
            hbuf.clear();
            let Ok(n) = header_reader.read_until(b'\n', &mut hbuf) else {
                break;
            };
            if n == 0 || hbuf.last() != Some(&b'\n') {
                break;
            }
            observe_header(state, String::from_utf8_lossy(&hbuf).trim_end());
        }
    }
    if file.seek(SeekFrom::Start(start as u64)).is_err() {
        return;
    }
    let mut reader = BufReader::new(file);
    let mut offset = start as usize;
    let mut buf = Vec::new();
    let mut local_events = Vec::new();
    let remaining = limit.saturating_sub(reply.events.len());
    let mut hit_limit = false;
    loop {
        buf.clear();
        let Ok(n) = reader.read_until(b'\n', &mut buf) else {
            break;
        };
        if n == 0 || buf.last() != Some(&b'\n') {
            break;
        }
        let line = String::from_utf8_lossy(&buf);
        if let Some(ev) = parse(state, line.trim_end(), offset) {
            if local_events.len() >= remaining {
                hit_limit = true;
                break;
            }
            local_events.push(ev);
        }
        offset += n;
    }
    if dedup_claude {
        local_events = keep_largest_per_message(local_events);
    }
    reply.events.extend(local_events);
    reply.cursors.insert(
        key,
        UsageCursor {
            offset: offset as i64,
            mtime,
        },
    );
    if hit_limit {
        reply.has_more = true;
    }
}

/// Scans local harness JSONL logs under `home` starting from `cursors`, returning up to `limit`
/// new usage deltas and updated file cursors.
pub fn scan_deltas(
    home: &Path,
    cursors: &BTreeMap<String, UsageCursor>,
    limit: usize,
) -> UsageDeltasReply {
    let limit = limit.clamp(1, MAX_USAGE_LIMIT);
    let mut reply = UsageDeltasReply::default();

    // Claude Code: `~/.claude*/projects/**/*.jsonl`.
    let mut claude_dirs: Vec<PathBuf> = std::fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(".claude"))
        })
        .map(|p| p.join("projects"))
        .collect();
    claude_dirs.sort();
    for dir in claude_dirs {
        for path in find_files(&dir, &is_jsonl) {
            scan_file_jsonl(
                &path,
                cursors,
                &mut reply,
                limit,
                true,
                &mut (),
                |_, _| {},
                |_, line, _| parse_claude_line(line),
            );
        }
    }

    // Codex: `~/.codex/sessions/**/*.jsonl`.
    for path in find_files(&home.join(".codex/sessions"), &is_jsonl) {
        let mut session = CodexSession {
            id: file_stem(&path),
            ..CodexSession::default()
        };
        scan_file_jsonl(
            &path,
            cursors,
            &mut reply,
            limit,
            false,
            &mut session,
            |s, line| s.observe(line),
            |s, line, ordinal| {
                s.observe(line);
                parse_codex_line(line, ordinal, s)
            },
        );
    }

    // Pi: `~/.pi/agent/sessions/**/*.jsonl` and `~/.pi/hq-sessions/**/*.jsonl`.
    for root in [
        home.join(".pi/agent/sessions"),
        home.join(".pi/hq-sessions"),
    ] {
        for path in find_files(&root, &is_jsonl) {
            let mut session = PiSession {
                id: file_stem(&path),
                ..PiSession::default()
            };
            scan_file_jsonl(
                &path,
                cursors,
                &mut reply,
                limit,
                false,
                &mut session,
                |s, line| s.observe(line),
                |s, line, _| {
                    s.observe(line);
                    parse_pi_line(line, s)
                },
            );
        }
    }

    // Kimi: `~/.kimi/sessions/**/wire.jsonl`.
    for path in find_files(&home.join(".kimi/sessions"), &|p| {
        p.file_name().is_some_and(|n| n == "wire.jsonl")
    }) {
        let session = path
            .parent()
            .and_then(|d| d.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        scan_file_jsonl(
            &path,
            cursors,
            &mut reply,
            limit,
            false,
            &mut (),
            |_, _| {},
            |_, line, ordinal| parse_kimi_line(line, &session, ordinal),
        );
    }

    reply
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_claude_and_codex_incrementally_with_cursors() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();

        let claude_dir = home.join(".claude/projects/demo");
        std::fs::create_dir_all(&claude_dir).unwrap();
        let claude_file = claude_dir.join("sess-1.jsonl");
        let line1 = r#"{"type":"assistant","sessionId":"cs-1","cwd":"/work/wt/s1","timestamp":"2026-04-01T10:00:00Z","message":{"id":"m1","model":"claude-sonnet-4-5","usage":{"input_tokens":1000,"output_tokens":250,"cache_read_input_tokens":400,"cache_creation_input_tokens":50}}}"#;
        std::fs::write(&claude_file, format!("{line1}\n")).unwrap();

        let codex_dir = home.join(".codex/sessions/2026/04/01");
        std::fs::create_dir_all(&codex_dir).unwrap();
        let codex_file = codex_dir.join("rollout-1.jsonl");
        let c1 = r#"{"type":"session_meta","payload":{"id":"cx-1","cwd":"/work/wt/s2"}}"#;
        let c2 = r#"{"type":"turn_context","payload":{"model":"gpt-5.3-codex"}}"#;
        let c3 = r#"{"type":"event_msg","timestamp":"2026-04-01T10:01:00Z","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":800,"output_tokens":120,"cached_input_tokens":200,"reasoning_output_tokens":40}}}}"#;
        std::fs::write(&codex_file, format!("{c1}\n{c2}\n{c3}\n")).unwrap();

        let first = scan_deltas(home, &BTreeMap::new(), DEFAULT_USAGE_LIMIT);
        assert!(!first.has_more);
        assert_eq!(first.events.len(), 2);
        let claude = first
            .events
            .iter()
            .find(|e| e.harness == "claude-code")
            .unwrap();
        assert_eq!(claude.input_tokens, 1400);
        assert_eq!(claude.output_tokens, 250);
        assert_eq!(claude.cwd.as_deref(), Some("/work/wt/s1"));
        let codex = first.events.iter().find(|e| e.harness == "codex").unwrap();
        assert_eq!(codex.input_tokens, 800);
        assert_eq!(codex.output_tokens, 120);
        assert_eq!(codex.cwd.as_deref(), Some("/work/wt/s2"));

        // Re-scanning with saved cursors yields no duplicates.
        let second = scan_deltas(home, &first.cursors, DEFAULT_USAGE_LIMIT);
        assert!(second.events.is_empty());

        // Appending a new Codex token_count line preserves session metadata from header.
        let c4 = r#"{"type":"event_msg","timestamp":"2026-04-01T10:02:00Z","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":300,"output_tokens":50,"cached_input_tokens":0,"reasoning_output_tokens":0}}}}"#;
        std::fs::write(&codex_file, format!("{c1}\n{c2}\n{c3}\n{c4}\n")).unwrap();
        let third = scan_deltas(home, &first.cursors, DEFAULT_USAGE_LIMIT);
        assert_eq!(third.events.len(), 1);
        assert_eq!(third.events[0].harness, "codex");
        assert_eq!(third.events[0].session_ref, "cx-1");
        assert_eq!(third.events[0].cwd.as_deref(), Some("/work/wt/s2"));
        assert_eq!(third.events[0].input_tokens, 300);
        assert_eq!(third.events[0].output_tokens, 50);
    }
}
