//! Meeting captions as they arrive from the Chrome extension: one append-only file per meeting in
//! `meet/` beside the bridge socket, kept until HQ has filed the meeting. Each record is one JSON
//! line. A line of speech keeps its id while Meet rewrites it, so the last record of an id counts.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A meeting that has said nothing for this long is over. The extension reports every minute while
/// it takes notes, so this is a closed laptop or a crashed browser.
const SILENT: Duration = Duration::from_secs(30 * 60);
/// A journal nobody collected is dropped after this long.
const KEEP: Duration = Duration::from_secs(14 * 24 * 60 * 60);
/// Far past any real meeting; only the end of a meeting is written past it.
const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_LINES_PER_MESSAGE: usize = 200;
const MAX_WHO_CHARS: usize = 80;
const MAX_TEXT_CHARS: usize = 8_000;
const MAX_TITLE_CHARS: usize = 200;

/// Where the journals of the bridge on `socket` are kept.
pub fn dir_for(socket: &Path) -> PathBuf {
    socket.parent().unwrap_or(Path::new(".")).join("meet")
}

/// A session id names a file, so it is held to what the extension makes.
fn file_of(dir: &Path, session: &str) -> io::Result<PathBuf> {
    let ok = (8..=64).contains(&session.len())
        && session
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !ok {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a meeting session id",
        ));
    }
    Ok(dir.join(format!("{session}.jsonl")))
}

fn cut(value: &Value, max: usize) -> String {
    value.as_str().unwrap_or("").chars().take(max).collect()
}

fn millis(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Appends one `meet_lines` message from the extension.
pub fn append(dir: &Path, msg: &Value, now: SystemTime) -> io::Result<()> {
    let path = file_of(dir, msg["session"].as_str().unwrap_or(""))?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let size = fs::metadata(&path).ok().map(|m| m.len());
    let mut records = Vec::new();
    if size.is_none() {
        let meeting = &msg["meeting"];
        records.push(json!({ "meeting": {
            "code": cut(&meeting["code"], 32),
            "title": cut(&meeting["title"], MAX_TITLE_CHARS),
            "started_at": meeting["started_at"].as_u64().unwrap_or_else(|| millis(now)),
        }}));
    }
    if size.unwrap_or(0) < MAX_BYTES {
        let lines = msg["lines"]
            .as_array()
            .map_or(&[] as &[Value], Vec::as_slice);
        for line in lines.iter().take(MAX_LINES_PER_MESSAGE) {
            let Some(id) = line["id"].as_u64() else {
                continue;
            };
            records.push(json!({
                "id": id,
                "who": cut(&line["who"], MAX_WHO_CHARS),
                "text": cut(&line["text"], MAX_TEXT_CHARS),
                "at": line["at"].as_u64().unwrap_or(0),
            }));
        }
    }
    if msg["ended"].as_bool() == Some(true) {
        records.push(json!({ "ended": millis(now) }));
    }
    // An empty report still says the meeting is going.
    if records.is_empty() {
        records.push(json!({ "beat": millis(now) }));
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&path)?;
    let mut block = String::new();
    for record in records {
        block.push_str(&record.to_string());
        block.push('\n');
    }
    file.write_all(block.as_bytes())?;
    file.set_modified(now)
}

struct Journal {
    meeting: Value,
    lines: BTreeMap<u64, Value>,
    ended: Option<u64>,
}

fn load(path: &Path) -> io::Result<Journal> {
    let mut journal = Journal {
        meeting: Value::Null,
        lines: BTreeMap::new(),
        ended: None,
    };
    // A line a crash cut short is skipped.
    for record in fs::read_to_string(path)?
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        if let Some(id) = record["id"].as_u64() {
            journal.lines.insert(id, record);
        } else if let Some(at) = record["ended"].as_u64() {
            journal.ended = Some(at);
        } else if record["meeting"].is_object() && journal.meeting.is_null() {
            journal.meeting = record["meeting"].clone();
        }
    }
    Ok(journal)
}

/// The finished meetings waiting to be filed, oldest first. Drops what was left too long.
pub fn list(dir: &Path, now: SystemTime) -> Vec<Value> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(session) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".jsonl"))
        else {
            continue;
        };
        let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else {
            continue;
        };
        let age = now.duration_since(modified).unwrap_or_default();
        if age > KEEP {
            let _ = fs::remove_file(&path);
            continue;
        }
        let Ok(journal) = load(&path) else {
            continue;
        };
        if journal.ended.is_none() && age < SILENT {
            continue;
        }
        out.push(json!({
            "session": session,
            "code": journal.meeting["code"],
            "title": journal.meeting["title"],
            "started_at": journal.meeting["started_at"],
            "ended_at": journal.ended.unwrap_or_else(|| millis(modified)),
            "lines": journal.lines.len(),
        }));
    }
    out.sort_by_key(|m| m["started_at"].as_u64());
    out
}

/// One meeting's lines in the order they were first said.
pub fn read(dir: &Path, session: &str) -> io::Result<Value> {
    let journal = load(&file_of(dir, session)?)?;
    let lines: Vec<Value> = journal
        .lines
        .into_values()
        .map(|l| json!({ "who": l["who"], "text": l["text"], "at": l["at"] }))
        .collect();
    Ok(json!({ "session": session, "meeting": journal.meeting, "lines": lines }))
}

/// Forgets a filed meeting. Removing one that is already gone is fine.
pub fn remove(dir: &Path, session: &str) -> io::Result<()> {
    match fs::remove_file(file_of(dir, session)?) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn lines(session: &str, lines: Value, ended: bool) -> Value {
        json!({
            "type": "meet_lines",
            "session": session,
            "meeting": { "code": "abc-defg-hij", "title": "Weekly sync", "started_at": 5 },
            "lines": lines,
            "ended": ended,
        })
    }

    const SESSION: &str = "m-0123456789abcdef";

    #[test]
    fn a_rewritten_line_counts_once_and_a_meeting_shows_when_it_ends() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("meet");
        let now = SystemTime::now();
        let first = json!([
            { "id": 2, "who": "Sam", "text": "we", "at": 2 },
            { "id": 1, "who": "You", "text": "hello", "at": 1 },
        ]);
        append(&dir, &lines(SESSION, first, false), now).unwrap();
        append(
            &dir,
            &lines(
                SESSION,
                json!([{ "id": 2, "who": "Sam", "text": "we agree", "at": 2 }]),
                false,
            ),
            now,
        )
        .unwrap();
        assert!(list(&dir, now).is_empty(), "still going");

        append(&dir, &lines(SESSION, json!([]), true), now).unwrap();
        let listed = list(&dir, now);
        assert_eq!(listed[0]["session"], SESSION);
        assert_eq!(listed[0]["title"], "Weekly sync");
        assert_eq!(listed[0]["lines"], 2);
        let got = read(&dir, SESSION).unwrap();
        assert_eq!(got["lines"][0]["text"], "hello");
        assert_eq!(got["lines"][1]["text"], "we agree");

        let mode = fs::metadata(dir.join(format!("{SESSION}.jsonl")))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        remove(&dir, SESSION).unwrap();
        remove(&dir, SESSION).unwrap();
        assert!(list(&dir, now).is_empty());
    }

    #[test]
    fn a_silent_meeting_is_over_and_an_old_one_is_dropped() {
        let tmp = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let said = json!([{ "id": 1, "who": "Sam", "text": "hi", "at": 1 }]);
        append(tmp.path(), &lines(SESSION, said, false), now).unwrap();
        assert!(list(tmp.path(), now + SILENT - Duration::from_secs(60)).is_empty());
        assert_eq!(
            list(tmp.path(), now + SILENT + Duration::from_secs(60)).len(),
            1
        );
        assert!(list(tmp.path(), now + KEEP + Duration::from_secs(60)).is_empty());
        assert!(read(tmp.path(), SESSION).is_err(), "the file is gone");
    }

    #[test]
    fn a_session_id_cannot_leave_the_folder() {
        let tmp = tempfile::tempdir().unwrap();
        for bad in ["../../etc/passwd", "a/b-cdefgh", "short", ""] {
            assert!(read(tmp.path(), bad).is_err(), "{bad}");
            assert!(append(tmp.path(), &lines(bad, json!([]), true), SystemTime::now()).is_err());
        }
    }
}
