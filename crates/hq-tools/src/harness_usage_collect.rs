//! Reads what the coding agents HQ's host runs have written about their own token use and records it
//! in the spend ledger, once per call. Only files and databases the agents already keep are read, and
//! only their numbers; see `harness_usage` for what is parsed.

use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::NaiveDateTime;
use hq_db::Database;
use hq_db::harness_sessions_registry::{HarnessSessionRow, STATUS_RUNNING, list};
use hq_db::task_outcomes::{TaskOutcome, upsert_if_fuller};
use hq_llm::cost::{ProviderClass, price_call};
use rusqlite::{Connection, OpenFlags, params};

use crate::harness_usage::{
    CodexSession, HarnessUsageEvent, PiSession, parse_claude_line, parse_codex_line,
    parse_kimi_line, parse_pi_line, read_copilot, read_opencode,
};

/// A session's calls can land slightly before it was registered or after its last update.
const MATCH_SLACK_BEFORE_SECS: i64 = 120;
const MATCH_SLACK_AFTER_SECS: i64 = 600;
const SESSION_LIST_LIMIT: usize = 500;
/// How deep to look under a harness's session directory.
const MAX_DEPTH: usize = 5;
/// Harnesses that bill through a subscription, so a dollar figure per call is not meaningful.
const FLAT_HARNESSES: &[&str] = &["kimi", "github-copilot"];
const ORIGIN_HARNESS: &str = "harness";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ScanReport {
    pub sources_read: usize,
    pub calls_recorded: usize,
}

/// The one HQ session a call belongs to: same harness, same working directory, and the call falls in
/// the session's lifetime. More than one candidate is ambiguous and matches none.
pub fn match_session(sessions: &[HarnessSessionRow], event: &HarnessUsageEvent) -> Option<String> {
    let cwd = event.cwd.as_deref().filter(|c| !c.is_empty())?;
    let mut hits = sessions.iter().filter(|s| {
        s.harness == event.harness
            && s.cwd == cwd
            && parse_registry_ts(&s.created_at).is_some_and(|c| event.ts >= c - MATCH_SLACK_BEFORE_SECS)
            // `updated_at` is the last state change, not the last activity, so a session that is
            // still running has no end yet.
            && (s.status == STATUS_RUNNING
                || parse_registry_ts(&s.updated_at).is_some_and(|u| event.ts <= u + MATCH_SLACK_AFTER_SECS))
    });
    match (hits.next(), hits.next()) {
        (Some(only), None) => Some(only.id.clone()),
        _ => None,
    }
}

fn parse_registry_ts(s: &str) -> Option<i64> {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
        .ok()
        .map(|t| t.and_utc().timestamp())
}

/// Turn one event into a ledger row. Pi and OpenCode record dollars themselves, subscription
/// harnesses are flat, and the rest are priced at list price, which is what the call would have
/// cost on the API and not necessarily what was billed.
fn outcome_for(event: &HarnessUsageEvent, sessions: &[HarnessSessionRow]) -> TaskOutcome {
    let class = if FLAT_HARNESSES.contains(&event.harness) {
        ProviderClass::Flat
    } else {
        ProviderClass::Metered
    };
    let priced = price_call(class, &event.model, &event.usage);
    let session_id = match_session(sessions, event)
        .unwrap_or_else(|| format!("external:{}:{}", event.harness, event.session_ref));
    let mut o = TaskOutcome::now(session_id, 0, event.model.clone(), event.harness, "harness");
    o.recorded_at = event.ts;
    o.input_tokens = Some(i64::from(event.usage.input));
    o.output_tokens = Some(i64::from(event.usage.output));
    o.cache_read_tokens = i64::from(event.usage.cache_read);
    o.cache_write_tokens = i64::from(event.usage.cache_write);
    o.reasoning_tokens = i64::from(event.usage.reasoning);
    o.cost_usd = priced.usd;
    o.provider_cost_usd = event.usage.billed_usd;
    o.cost_source = priced.source.as_str().to_string();
    o.origin = ORIGIN_HARNESS.to_string();
    o.external_id = Some(format!("{}:{}", event.harness, event.source_id));
    o
}

fn record(
    db: &Database,
    events: &[HarnessUsageEvent],
    sessions: &[HarnessSessionRow],
) -> Result<usize> {
    db.with_conn(|conn| {
        let tx = hq_db::write_tx::immediate(conn)?;
        let mut new = 0;
        for e in events {
            if upsert_if_fuller(&tx, &outcome_for(e, sessions))? {
                new += 1;
            }
        }
        tx.commit()?;
        Ok(new)
    })
}

fn state(db: &Database, path: &Path) -> Result<Option<(i64, i64)>> {
    let key = path.to_string_lossy().to_string();
    db.with_conn(|conn| {
        Ok(conn
            .query_row(
                "SELECT size, mtime FROM harness_usage_files WHERE path = ?1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok())
    })
}

fn save_state(db: &Database, path: &Path, size: i64, mtime: i64) -> Result<()> {
    let key = path.to_string_lossy().to_string();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO harness_usage_files (path, size, mtime) VALUES (?1, ?2, ?3)
             ON CONFLICT(path) DO UPDATE SET size = excluded.size, mtime = excluded.mtime",
            params![key, size, mtime],
        )?;
        Ok(())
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

/// Every file matching `want` under `root`, to a bounded depth. Symlinks are never followed, so a
/// link planted in a session directory cannot pull in files from elsewhere.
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
    out
}

/// Used as the session id until the file's own header says otherwise, so two files with no header
/// can never produce the same call id.
fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|n| n.to_string_lossy().chars().take(128).collect())
        .unwrap_or_default()
}

fn is_jsonl(p: &Path) -> bool {
    p.extension().is_some_and(|e| e == "jsonl")
}

/// Read the part of each JSONL file added since last time, line by line, handing every complete
/// line and its byte offset to `parse`. The saved position is the end of the last complete line, so
/// a line still being written is read whole next time, and a file that shrank is read from the top.
/// A line that is not valid UTF-8 is read lossily rather than ending the file.
fn scan_jsonl(
    db: &Database,
    files: Vec<PathBuf>,
    sessions: &[HarnessSessionRow],
    report: &mut ScanReport,
    finish: &dyn Fn(Vec<HarnessUsageEvent>) -> Vec<HarnessUsageEvent>,
    mut parse: impl FnMut(&str, usize, &mut dyn FnMut(HarnessUsageEvent), &Path),
) -> Result<()> {
    for path in files {
        let Some((size, mtime)) = file_signature(&path) else {
            continue;
        };
        let saved = state(db, &path)?;
        if saved == Some((size, mtime)) {
            continue;
        }
        let start = saved.map_or(0, |(offset, _)| offset).clamp(0, size);
        let start = if saved.is_some_and(|(offset, _)| offset > size) {
            0
        } else {
            start
        };
        let Ok(mut file) = File::open(&path) else {
            continue;
        };
        if file.seek(SeekFrom::Start(start as u64)).is_err() {
            continue;
        }
        let mut reader = BufReader::new(file);
        let mut events = Vec::new();
        let mut offset = start as usize;
        let mut buf = Vec::new();
        loop {
            buf.clear();
            let Ok(n) = reader.read_until(b'\n', &mut buf) else {
                break;
            };
            if n == 0 || buf.last() != Some(&b'\n') {
                // End of file, or a line still being written: leave it for the next scan.
                break;
            }
            let line = String::from_utf8_lossy(&buf);
            parse(line.trim_end(), offset, &mut |e| events.push(e), &path);
            offset += n;
        }
        report.calls_recorded += record(db, &finish(events), sessions)?;
        report.sources_read += 1;
        save_state(db, &path, offset as i64, mtime)?;
    }
    Ok(())
}

/// A Claude transcript repeats a message's line once per content block. Keep one event per message,
/// with the largest output seen, so a first line written before the answer was complete cannot win.
fn keep_largest_per_message(events: Vec<HarnessUsageEvent>) -> Vec<HarnessUsageEvent> {
    let mut by_id: std::collections::HashMap<String, HarnessUsageEvent> =
        std::collections::HashMap::new();
    let mut order = Vec::new();
    for e in events {
        match by_id.get_mut(&e.source_id) {
            Some(kept) if kept.usage.output >= e.usage.output => {}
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

fn keep_all(events: Vec<HarnessUsageEvent>) -> Vec<HarnessUsageEvent> {
    events
}

fn open_readonly(path: &Path) -> Option<Connection> {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()
}

/// Scan every harness's usage records under `home` and record the calls not seen before.
pub fn scan(db: &Database, home: &Path) -> Result<ScanReport> {
    let report = scan_sources(db, home)?;
    // Spend just landed, so this is when a desk can cross its cap.
    if let Err(e) = crate::desk_cap::enforce(db) {
        tracing::warn!(error = %e, "harness usage: desk caps were not checked");
    }
    Ok(report)
}

fn known_harness(name: &str) -> Option<&'static str> {
    match name {
        "claude-code" => Some("claude-code"),
        "codex" => Some("codex"),
        "pi" => Some("pi"),
        "kimi" => Some("kimi"),
        "opencode" => Some("opencode"),
        "github-copilot" => Some("github-copilot"),
        _ => None,
    }
}

fn host_cursor_prefix(host_name: &str) -> String {
    format!("host:{host_name}:")
}

/// Returns the saved file cursors for `host_name` from `harness_usage_files`.
pub fn host_cursors(
    db: &Database,
    host_name: &str,
) -> Result<std::collections::BTreeMap<String, hq_host::UsageCursor>> {
    let prefix = host_cursor_prefix(host_name);
    let like = format!("{prefix}%");
    db.with_conn(|conn| {
        let mut stmt =
            conn.prepare("SELECT path, size, mtime FROM harness_usage_files WHERE path LIKE ?1")?;
        let rows = stmt.query_map(params![like], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut out = std::collections::BTreeMap::new();
        for row in rows {
            let (full_key, offset, mtime) = row?;
            if let Some(rel) = full_key.strip_prefix(&prefix) {
                out.insert(rel.to_string(), hq_host::UsageCursor { offset, mtime });
            }
        }
        Ok(out)
    })
}

/// Earliest plausible harness usage timestamp (2020-01-01T00:00:00Z).
const MIN_VALID_TS: i64 = 1_577_836_800;
/// Maximum future clock skew accepted on remote `host.usage` timestamps (24 hours).
const MAX_FUTURE_SKEW_SECS: i64 = 86_400;
/// Maximum byte length of remote cursor keys and string identifiers.
const MAX_CURSOR_KEY_LEN: usize = 512;
const MAX_FIELD_LEN: usize = 256;
/// Maximum cursor entries accepted from one remote `host.usage` reply.
const MAX_CURSORS_PER_REPLY: usize = 500;

fn valid_remote_ts(ts: i64, now: i64) -> bool {
    ts >= MIN_VALID_TS && ts <= now.saturating_add(MAX_FUTURE_SKEW_SECS)
}

fn valid_remote_cursor_key(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_CURSOR_KEY_LEN
        && !path.bytes().any(|b| b < 0x20 || b == 0x7f)
        && !Path::new(path)
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
}

fn valid_remote_cursor(cursor: hq_host::UsageCursor, now: i64) -> bool {
    cursor.offset >= 0
        && cursor.mtime >= 0
        && cursor.mtime <= now.saturating_add(MAX_FUTURE_SKEW_SECS)
}

/// Ingests one `host.usage` delta batch shipped from `hq-host` into `task_outcomes` (matching
/// active/recent `harness_sessions` so `helper_scorecard` populates real `total_tokens` and
/// `total_cost_usd`) and advances the saved cursors for `host_name`.
pub fn ingest_host_deltas(
    db: &Database,
    host_name: &str,
    reply: &hq_host::UsageDeltasReply,
) -> Result<ScanReport> {
    let now = chrono::Utc::now().timestamp();
    let sessions = db.with_conn(|c| list(c, None, SESSION_LIST_LIMIT))?;
    let events: Vec<HarnessUsageEvent> = reply
        .events
        .iter()
        .filter_map(|d| {
            let harness = known_harness(&d.harness)?;
            if d.source_id.is_empty()
                || d.source_id.len() > MAX_FIELD_LEN
                || d.session_ref.len() > MAX_FIELD_LEN
                || d.model.len() > MAX_FIELD_LEN
                || !valid_remote_ts(d.ts, now)
            {
                return None;
            }
            if let Some(usd) = d.billed_usd
                && (!usd.is_finite() || usd < 0.0)
            {
                return None;
            }
            Some(HarnessUsageEvent {
                harness,
                source_id: d.source_id.clone(),
                session_ref: d.session_ref.clone(),
                cwd: d.cwd.clone(),
                ts: d.ts,
                model: d.model.clone(),
                usage: hq_llm::cost::Usage {
                    input: d.input_tokens,
                    output: d.output_tokens,
                    cache_read: d.cache_read_tokens,
                    cache_write: d.cache_write_tokens,
                    reasoning: d.reasoning_tokens,
                    billed_usd: d.billed_usd,
                },
            })
        })
        .collect();
    let calls_recorded = record(db, &events, &sessions)?;
    let prefix = host_cursor_prefix(host_name);
    let mut sources_read = 0;
    for (path, cursor) in reply.cursors.iter().take(MAX_CURSORS_PER_REPLY) {
        if !valid_remote_cursor_key(path) || !valid_remote_cursor(*cursor, now) {
            continue;
        }
        let key = PathBuf::from(format!("{prefix}{path}"));
        save_state(db, &key, cursor.offset, cursor.mtime)?;
        sources_read += 1;
    }
    if calls_recorded > 0
        && let Err(e) = crate::desk_cap::enforce(db)
    {
        tracing::warn!(error = %e, "harness usage: desk caps were not checked");
    }
    Ok(ScanReport {
        sources_read,
        calls_recorded,
    })
}

fn scan_sources(db: &Database, home: &Path) -> Result<ScanReport> {
    let sessions = db.with_conn(|c| list(c, None, SESSION_LIST_LIMIT))?;
    let mut report = ScanReport::default();

    // Claude Code: one config directory per account (`~/.claude`, `~/.claude-<name>`).
    let claude_dirs: Vec<PathBuf> = std::fs::read_dir(home)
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
    for dir in claude_dirs {
        scan_jsonl(
            db,
            find_files(&dir, &is_jsonl),
            &sessions,
            &mut report,
            &keep_largest_per_message,
            |line, _, emit, _| {
                if let Some(e) = parse_claude_line(line) {
                    emit(e);
                }
            },
        )?;
    }

    // Codex: one rollout file per session, with the session's id and model near the top.
    let codex_files = find_files(&home.join(".codex/sessions"), &is_jsonl);
    for path in codex_files {
        let mut session = CodexSession {
            id: file_stem(&path),
            ..CodexSession::default()
        };
        scan_jsonl(
            db,
            vec![path],
            &sessions,
            &mut report,
            &keep_all,
            |line, i, emit, _| {
                session.observe(line);
                if let Some(e) = parse_codex_line(line, i, &session) {
                    emit(e);
                }
            },
        )?;
    }

    // Pi: interactive sessions and the ones HQ launches in its own directory.
    for root in [
        home.join(".pi/agent/sessions"),
        home.join(".pi/hq-sessions"),
    ] {
        for path in find_files(&root, &is_jsonl) {
            let mut session = PiSession {
                id: file_stem(&path),
                ..PiSession::default()
            };
            scan_jsonl(
                db,
                vec![path],
                &sessions,
                &mut report,
                &keep_all,
                |line, _, emit, _| {
                    session.observe(line);
                    if let Some((e, _)) = parse_pi_line(line, &session) {
                        emit(e);
                    }
                },
            )?;
        }
    }

    // Kimi: the session id is the directory holding `wire.jsonl`; its model is not in the records.
    let kimi_files = find_files(&home.join(".kimi/sessions"), &|p| {
        p.file_name().is_some_and(|n| n == "wire.jsonl")
    });
    for path in kimi_files {
        scan_jsonl(
            db,
            vec![path],
            &sessions,
            &mut report,
            &keep_all,
            |line, i, emit, p| {
                let session = p
                    .parent()
                    .and_then(|d| d.file_name())
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                if let Some(e) = parse_kimi_line(line, &session, i, "") {
                    emit(e);
                }
            },
        )?;
    }

    scan_sqlite(
        db,
        &home.join(".local/share/opencode/opencode.db"),
        &sessions,
        &mut report,
        read_opencode,
    )?;
    scan_sqlite(
        db,
        &home.join(".copilot/session-store.db"),
        &sessions,
        &mut report,
        read_copilot,
    )?;
    Ok(report)
}

/// A SQLite source resumes from a cursor, kept in `size`: a millisecond time for OpenCode and a row
/// id for Copilot, so `after` means whatever that source orders by.
fn scan_sqlite(
    db: &Database,
    path: &Path,
    sessions: &[HarnessSessionRow],
    report: &mut ScanReport,
    read: impl Fn(&Connection, i64) -> rusqlite::Result<Vec<HarnessUsageEvent>>,
) -> Result<()> {
    if !path.is_file() {
        return Ok(());
    }
    let Some(conn) = open_readonly(path) else {
        tracing::debug!("harness usage: a database could not be opened read-only");
        return Ok(());
    };
    let after = state(db, path)?.map_or(0, |(cursor, _)| cursor);
    let events = match read(&conn, after) {
        Ok(events) => events,
        Err(e) => {
            tracing::warn!(error = %e, "harness usage: a database could not be read, its layout may have changed");
            return Ok(());
        }
    };
    report.calls_recorded += record(db, &events, sessions)?;
    report.sources_read += 1;
    // OpenCode's cursor is a time, Copilot's an id; both are the largest value just read. Events
    // carry seconds, so the time cursor is derived from the same rows by the reader's own ordering.
    let cursor = events
        .iter()
        .filter_map(|e| e.source_id.parse::<i64>().ok())
        .max()
        .or_else(|| events.iter().map(|e| e.ts * 1000).max())
        .map_or(after, |c| c.max(after));
    save_state(db, path, cursor, 0)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::usage_ledger::{GroupBy, grouped_usage};
    use std::io::Write;

    fn write(path: &Path, lines: &[&str]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut f = File::create(path).unwrap();
        for l in lines {
            writeln!(f, "{l}").unwrap();
        }
    }

    fn claude_line(id: &str, session: &str, cwd: &str) -> String {
        format!(
            r#"{{"type":"assistant","sessionId":"{session}","cwd":"{cwd}","timestamp":"2026-10-08T10:00:00Z","message":{{"id":"{id}","model":"claude-haiku-5.5","usage":{{"input_tokens":2,"output_tokens":50,"cache_read_input_tokens":1000,"cache_creation_input_tokens":30}}}}}}"#
        )
    }

    fn home_with_claude() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(".claude/projects/-w/s1.jsonl");
        // The same message id appears twice, as Claude writes it once per content block.
        write(
            &file,
            &[
                &claude_line("m1", "s1", "/w"),
                &claude_line("m1", "s1", "/w"),
                &claude_line("m2", "s1", "/w"),
            ],
        );
        (dir, file)
    }

    #[test]
    fn a_growing_transcript_is_counted_once_per_call_however_often_it_is_read() {
        let (home, file) = home_with_claude();
        let db = Database::open_memory().unwrap();

        let first = scan(&db, home.path()).unwrap();
        assert_eq!(
            first.calls_recorded, 2,
            "duplicate lines of one message count once"
        );

        // Unchanged file: skipped outright.
        assert_eq!(scan(&db, home.path()).unwrap().calls_recorded, 0);

        // The file grows; the old calls are not counted again, the new one is.
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap();
        writeln!(f, "{}", claude_line("m3", "s1", "/w")).unwrap();
        drop(f);
        // Make the signature differ even on a coarse clock.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert_eq!(scan(&db, home.path()).unwrap().calls_recorded, 1);

        let rows = db
            .with_conn(|c| grouped_usage(c, 0, GroupBy::Origin))
            .unwrap();
        assert_eq!((rows[0].key.as_str(), rows[0].calls), ("harness", 3));
        assert_eq!(rows[0].cache_read_tokens, 3000);
    }

    #[test]
    fn harness_calls_never_count_toward_a_global_budget() {
        let (home, _) = home_with_claude();
        let db = Database::open_memory().unwrap();
        scan(&db, home.path()).unwrap();
        let spent = db
            .with_conn(|c| {
                hq_db::usage_ledger::scope_spend(
                    c,
                    &hq_core::config::BudgetScope::Global,
                    0,
                    i64::MAX,
                )
            })
            .unwrap();
        assert_eq!(spent, 0.0);
        let harness = db
            .with_conn(|c| {
                hq_db::usage_ledger::scope_spend(
                    c,
                    &hq_core::config::BudgetScope::Origin("harness".into()),
                    0,
                    i64::MAX,
                )
            })
            .unwrap();
        assert!(
            harness > 0.0,
            "the same calls are visible to an origin:harness budget"
        );
    }

    fn register(db: &Database, id: &str, harness: &str, cwd: &str) {
        use hq_db::harness_sessions_registry::{NewSession, Placement, insert};
        let placement = Placement {
            host: "local",
            agent_name: id,
            workspace_id: "w",
            pane_id: "p",
        };
        db.with_conn(|c| {
            insert(
                c,
                &NewSession {
                    id,
                    harness,
                    label: id,
                    cwd,
                    mission_id: None,
                    placement,
                    purpose: None,
                },
            )
        })
        .unwrap();
    }

    fn event_at(
        db: &Database,
        harness: &'static str,
        cwd: &str,
    ) -> (HarnessUsageEvent, Vec<HarnessSessionRow>) {
        let now = chrono::Utc::now().timestamp();
        let sessions = db.with_conn(|c| list(c, None, 10)).unwrap();
        let event = HarnessUsageEvent {
            harness,
            source_id: "e".into(),
            session_ref: "ref".into(),
            cwd: Some(cwd.into()),
            ts: now,
            model: "m".into(),
            usage: Default::default(),
        };
        (event, sessions)
    }

    #[test]
    fn a_call_is_filed_under_the_one_hq_session_that_was_running_there() {
        let db = Database::open_memory().unwrap();
        register(&db, "hs-1", "claude-code", "/w");
        register(&db, "hs-2", "codex", "/w");
        let (event, sessions) = event_at(&db, "claude-code", "/w");
        assert_eq!(match_session(&sessions, &event).as_deref(), Some("hs-1"));
        // Another directory, or a harness HQ did not start there, matches nothing.
        let (other_dir, _) = event_at(&db, "claude-code", "/elsewhere");
        assert_eq!(match_session(&sessions, &other_dir), None);
        let (other_harness, _) = event_at(&db, "pi", "/w");
        assert_eq!(match_session(&sessions, &other_harness), None);
    }

    #[test]
    fn two_sessions_in_one_directory_are_ambiguous_and_match_neither() {
        let db = Database::open_memory().unwrap();
        register(&db, "hs-1", "claude-code", "/w");
        register(&db, "hs-2", "claude-code", "/w");
        let (event, sessions) = event_at(&db, "claude-code", "/w");
        assert_eq!(match_session(&sessions, &event), None);
    }

    #[test]
    fn subscription_harnesses_are_flat_and_recorded_dollars_are_kept() {
        let mut e = HarnessUsageEvent {
            harness: "github-copilot",
            source_id: "1".into(),
            session_ref: "r".into(),
            cwd: None,
            ts: 1,
            model: "gpt-x".into(),
            usage: hq_llm::cost::Usage {
                input: 10,
                output: 5,
                ..Default::default()
            },
        };
        assert_eq!(outcome_for(&e, &[]).cost_source, "flat");
        e.harness = "pi";
        e.usage.billed_usd = Some(0.02);
        let o = outcome_for(&e, &[]);
        assert_eq!(
            (o.cost_source.as_str(), o.cost_usd, o.session_id.as_str()),
            ("provider", 0.02, "external:pi:r")
        );
    }

    #[test]
    fn a_line_still_being_written_is_read_whole_on_the_next_scan() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join(".claude/projects/-w/s1.jsonl");
        let full = claude_line("m1", "s1", "/w");
        let (head, tail) = full.split_at(full.len() / 2);
        write(&file, &[&claude_line("m0", "s1", "/w")]);
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap();
        write!(f, "{head}").unwrap();
        drop(f);
        let db = Database::open_memory().unwrap();
        assert_eq!(scan(&db, home.path()).unwrap().calls_recorded, 1);

        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap();
        writeln!(f, "{tail}").unwrap();
        drop(f);
        assert_eq!(scan(&db, home.path()).unwrap().calls_recorded, 1);
        assert_eq!(scan(&db, home.path()).unwrap().calls_recorded, 0);
    }

    #[test]
    fn a_line_that_is_not_utf8_does_not_end_the_file() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join(".claude/projects/-w/s1.jsonl");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut f = File::create(&file).unwrap();
        f.write_all(b"\xff\xfe not json\n").unwrap();
        writeln!(f, "{}", claude_line("m1", "s1", "/w")).unwrap();
        drop(f);
        let db = Database::open_memory().unwrap();
        assert_eq!(scan(&db, home.path()).unwrap().calls_recorded, 1);
    }

    #[test]
    fn a_symlink_in_a_session_directory_is_not_followed() {
        let home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        write(
            &outside.path().join("other.jsonl"),
            &[&claude_line("m9", "s9", "/x")],
        );
        let projects = home.path().join(".claude/projects");
        std::fs::create_dir_all(&projects).unwrap();
        std::os::unix::fs::symlink(outside.path(), projects.join("link")).unwrap();
        let db = Database::open_memory().unwrap();
        assert_eq!(scan(&db, home.path()).unwrap().calls_recorded, 0);
    }

    #[test]
    fn of_a_messages_repeated_lines_the_largest_output_wins() {
        let mk = |out: u32| {
            let mut e = parse_claude_line(&claude_line("m1", "s1", "/w")).unwrap();
            e.usage.output = out;
            e
        };
        let kept = keep_largest_per_message(vec![mk(5), mk(50), mk(20)]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].usage.output, 50);
    }

    #[test]
    fn a_session_that_is_still_running_keeps_matching_after_its_last_state_change() {
        let db = Database::open_memory().unwrap();
        register(&db, "hs-1", "claude-code", "/w");
        db.with_conn(|c| {
            c.execute(
                "UPDATE harness_sessions SET updated_at = datetime('now', '-3 hours')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let (event, sessions) = event_at(&db, "claude-code", "/w");
        assert_eq!(match_session(&sessions, &event).as_deref(), Some("hs-1"));
        db.with_conn(|c| {
            c.execute("UPDATE harness_sessions SET status = 'exited'", [])?;
            Ok(())
        })
        .unwrap();
        let (event, sessions) = event_at(&db, "claude-code", "/w");
        assert_eq!(
            match_session(&sessions, &event),
            None,
            "an exited session has an end"
        );
    }

    #[test]
    fn ingest_host_deltas_populates_task_outcomes_and_helper_scorecard() {
        let db = Database::open_memory().unwrap();
        register(&db, "hs-remote-1", "claude-code", "/remote/wt/s1");
        let now = chrono::Utc::now().timestamp();
        let mut cursors = std::collections::BTreeMap::new();
        cursors.insert(
            "/Users/example/.claude/projects/demo/s1.jsonl".to_string(),
            hq_host::UsageCursor {
                offset: 512,
                mtime: now,
            },
        );
        let reply = hq_host::UsageDeltasReply {
            events: vec![hq_host::UsageDelta {
                harness: "claude-code".to_string(),
                source_id: "msg-remote-1".to_string(),
                session_ref: "cs-remote-1".to_string(),
                cwd: Some("/remote/wt/s1".to_string()),
                ts: now,
                model: "anthropic/claude-haiku-5.5".to_string(),
                input_tokens: 10_000,
                output_tokens: 2_000,
                cache_read_tokens: 4_000,
                cache_write_tokens: 500,
                reasoning_tokens: 0,
                billed_usd: None,
            }],
            cursors,
            has_more: false,
        };

        let report = ingest_host_deltas(&db, "macbook", &reply).unwrap();
        assert_eq!(report.calls_recorded, 1);
        assert_eq!(report.sources_read, 1);

        // Cursors are persisted under the host prefix and re-ingestion is idempotent.
        let saved = host_cursors(&db, "macbook").unwrap();
        assert_eq!(
            saved
                .get("/Users/example/.claude/projects/demo/s1.jsonl")
                .map(|c| c.offset),
            Some(512)
        );
        let repeat = ingest_host_deltas(&db, "macbook", &reply).unwrap();
        assert_eq!(repeat.calls_recorded, 0);

        // helper_scorecard rolls up the ingested task_outcomes into real tokens and USD.
        let rows = db
            .with_conn(|c| hq_db::helper_scorecard::rollup(c, 30, None))
            .unwrap();
        let row = rows
            .iter()
            .find(|r| r.harness == "claude-code")
            .expect("scorecard row for claude-code");
        assert_eq!(row.total_tokens, 12_000);
        assert!(row.total_cost_usd > 0.0, "expected positive cost_usd");
    }

    #[test]
    fn ingest_host_deltas_rejects_invalid_billed_usd_timestamps_and_cursor_keys() {
        let db = Database::open_memory().unwrap();
        let now = chrono::Utc::now().timestamp();
        let mk_event = |id: &str, ts: i64, billed_usd: Option<f64>| hq_host::UsageDelta {
            harness: "pi".to_string(),
            source_id: id.to_string(),
            session_ref: "s1".to_string(),
            cwd: Some("/w".to_string()),
            ts,
            model: "claude-haiku-5.5".to_string(),
            input_tokens: 100,
            output_tokens: 50,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            billed_usd,
        };

        let mut cursors = std::collections::BTreeMap::new();
        cursors.insert(
            String::new(),
            hq_host::UsageCursor {
                offset: 10,
                mtime: now,
            },
        );
        cursors.insert(
            "../etc/passwd".to_string(),
            hq_host::UsageCursor {
                offset: 10,
                mtime: now,
            },
        );
        cursors.insert(
            "bad\nkey".to_string(),
            hq_host::UsageCursor {
                offset: 10,
                mtime: now,
            },
        );
        cursors.insert(
            "x".repeat(MAX_CURSOR_KEY_LEN + 1),
            hq_host::UsageCursor {
                offset: 10,
                mtime: now,
            },
        );
        cursors.insert(
            "/valid/neg-offset.jsonl".to_string(),
            hq_host::UsageCursor {
                offset: -1,
                mtime: now,
            },
        );
        cursors.insert(
            "/valid/future-mtime.jsonl".to_string(),
            hq_host::UsageCursor {
                offset: 10,
                mtime: now + 10 * 86_400,
            },
        );
        cursors.insert(
            "/valid/ok.jsonl".to_string(),
            hq_host::UsageCursor {
                offset: 256,
                mtime: now,
            },
        );

        let reply = hq_host::UsageDeltasReply {
            events: vec![
                mk_event("neg-usd", now, Some(-0.5)),
                mk_event("nan-usd", now, Some(f64::NAN)),
                mk_event("inf-usd", now, Some(f64::INFINITY)),
                mk_event("old-ts", 100, Some(0.01)),
                mk_event("future-ts", now + 10 * 86_400, Some(0.01)),
                mk_event("", now, Some(0.01)),
                mk_event("valid-ok", now, Some(0.02)),
            ],
            cursors,
            has_more: false,
        };

        let report = ingest_host_deltas(&db, "remote1", &reply).unwrap();
        assert_eq!(report.calls_recorded, 1, "only the valid event is recorded");
        assert_eq!(report.sources_read, 1, "only the valid cursor is saved");
        let saved = host_cursors(&db, "remote1").unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved.get("/valid/ok.jsonl").map(|c| c.offset), Some(256));
    }

    #[test]
    fn claude_message_split_across_batches_updates_to_final_token_counts() {
        let db = Database::open_memory().unwrap();
        register(&db, "hs-split", "claude-code", "/w");
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join(".claude/projects/-w/s1.jsonl");
        let now_rfc3339 = chrono::Utc::now().to_rfc3339();
        let line1 = format!(
            r#"{{"type":"assistant","sessionId":"s1","cwd":"/w","timestamp":"{now_rfc3339}","message":{{"id":"msg-split","model":"claude-haiku-5.5","usage":{{"input_tokens":10,"output_tokens":12,"cache_read_input_tokens":100,"cache_creation_input_tokens":5}}}}}}"#
        );
        let line2 = format!(
            r#"{{"type":"assistant","sessionId":"s1","cwd":"/w","timestamp":"{now_rfc3339}","message":{{"id":"msg-split","model":"claude-haiku-5.5","usage":{{"input_tokens":10,"output_tokens":240,"cache_read_input_tokens":100,"cache_creation_input_tokens":5}}}}}}"#
        );
        write(&file, &[&line1, &line2]);

        // Batch 1 (limit=1) reads only line 1 (12 output tokens).
        let c0 = host_cursors(&db, "macbook").unwrap();
        let batch1 = hq_host::usage::scan_deltas(home.path(), &c0, 1);
        assert_eq!(batch1.events.len(), 1);
        assert!(batch1.has_more);
        assert_eq!(batch1.events[0].output_tokens, 12);
        let r1 = ingest_host_deltas(&db, "macbook", &batch1).unwrap();
        assert_eq!(r1.calls_recorded, 1);

        // Batch 2 resumes from saved cursor and reads line 2 (240 output tokens) for the same msg.
        let c1 = host_cursors(&db, "macbook").unwrap();
        let batch2 = hq_host::usage::scan_deltas(home.path(), &c1, 10);
        assert_eq!(batch2.events.len(), 1);
        assert_eq!(batch2.events[0].output_tokens, 240);
        let r2 = ingest_host_deltas(&db, "macbook", &batch2).unwrap();
        assert_eq!(r2.calls_recorded, 1);

        // Re-ingesting the smaller batch 1 must NOT downgrade the stored row.
        let downgrade = ingest_host_deltas(&db, "macbook", &batch1).unwrap();
        assert_eq!(downgrade.calls_recorded, 0);

        let (count, output): (i64, i64) = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*), COALESCE(SUM(output_tokens), 0) FROM task_outcomes WHERE external_id = 'claude-code:msg-split'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .unwrap();
        assert_eq!(count, 1, "still one row for the split message");
        assert_eq!(
            output, 240,
            "updated to the fuller/final output token count"
        );
    }
}
