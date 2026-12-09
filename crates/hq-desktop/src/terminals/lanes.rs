//! Browser lanes: what the Browser tests place of the back office shows.
//!
//! Whatever runs a browser lane on this computer writes one file per lane,
//! `~/.hq/desktop/lanes/<id>.json`, atomically (write a temporary file, rename it over). This reads
//! that folder on each look. Every field is treated as untrusted: the file may be half written by
//! an older runner or planted by anything that can write to the owner's home, so strings are cut
//! to a length, states and engines are a fixed list, and a file that does not parse or is too
//! large is skipped, never an error. Nothing here is ever shown as markup; the page uses
//! `textContent`.

use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Most lanes one look returns, newest first. A runner that leaves thousands would otherwise make
/// every poll slow.
const MAX_LANES: usize = 24;
/// A lane file larger than this is not one a runner wrote.
const MAX_FILE: u64 = 16 * 1024;
/// An ended lane older than this is left out even when the runner has not removed its file yet.
const KEEP_ENDED_SECS: u64 = 24 * 60 * 60;

const STATES: [&str; 6] = [
    "starting", "running", "waiting", "passed", "failed", "stopped",
];
const ENGINES: [&str; 2] = ["ekyuma", "chromium"];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Lane {
    pub id: String,
    pub engine: String,
    pub title: String,
    /// An origin such as `http://localhost:3000`, never a full URL with a path or query.
    pub target: String,
    pub state: String,
    /// The current or last step, one line.
    pub step: String,
    pub steps_done: u32,
    pub steps_total: Option<u32>,
    pub started_at: u64,
    pub ended_at: Option<u64>,
    /// `hq`, `helper:<name>` or `owner`.
    pub started_by: String,
    pub trace: Option<String>,
    pub frame: Option<String>,
    /// The terminal or helper that drives this lane, to open it with Take over.
    pub pane: Option<String>,
}

/// What a file may say. Everything optional: a field a runner does not know yet is left out.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Raw {
    id: Option<String>,
    engine: Option<String>,
    title: Option<String>,
    target: Option<String>,
    state: Option<String>,
    step: Option<String>,
    steps_done: Option<u64>,
    steps_total: Option<u64>,
    started_at: Option<u64>,
    ended_at: Option<u64>,
    started_by: Option<String>,
    trace: Option<String>,
    frame: Option<String>,
    pane: Option<String>,
}

/// `s` with control characters dropped, cut to `max` characters.
fn clean(s: &str, max: usize) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Only the origin of a target: scheme, host and port. A path, query or login in a URL are left
/// off, since they may hold a token.
fn origin(s: &str) -> String {
    let s = clean(s, 200);
    let Some((scheme, rest)) = s.split_once("://") else {
        return String::new();
    };
    if !matches!(scheme, "http" | "https") {
        return String::new();
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    // A login (`user:pass@host`) is dropped.
    let host = host.rsplit('@').next().unwrap_or("");
    if host.is_empty() {
        return String::new();
    }
    format!("{scheme}://{host}")
}

fn path_field(v: Option<String>) -> Option<String> {
    let v = clean(&v?, 400);
    // Only an absolute path: a relative one would mean nothing to the person.
    v.starts_with('/').then_some(v)
}

fn lane_from(raw: Raw, file_stem: &str, now: u64) -> Option<Lane> {
    // The file's own name is the id; a different id inside is not trusted.
    let id = clean(file_stem, 64);
    if id.is_empty() {
        return None;
    }
    let state = raw.state.unwrap_or_default();
    if !STATES.contains(&state.as_str()) {
        return None;
    }
    let engine = raw.engine.unwrap_or_default();
    let engine = if ENGINES.contains(&engine.as_str()) {
        engine
    } else {
        "chromium".to_string()
    };
    let started_at = raw.started_at.unwrap_or(0);
    let ended = matches!(state.as_str(), "passed" | "failed" | "stopped");
    let ended_at = raw.ended_at.filter(|_| ended);
    if let Some(end) = ended_at
        && now.saturating_sub(end) > KEEP_ENDED_SECS
    {
        return None;
    }
    let by = clean(&raw.started_by.unwrap_or_default(), 80);
    let started_by = if by == "hq" || by == "owner" || by.starts_with("helper:") {
        by
    } else {
        "hq".to_string()
    };
    let done = raw.steps_done.unwrap_or(0).min(100_000) as u32;
    Some(Lane {
        id,
        engine,
        title: clean(&raw.title.unwrap_or_default(), 100),
        target: origin(&raw.target.unwrap_or_default()),
        state,
        step: clean(&raw.step.unwrap_or_default(), 140),
        steps_done: done,
        steps_total: raw.steps_total.map(|t| t.min(100_000) as u32),
        started_at,
        ended_at,
        started_by,
        trace: path_field(raw.trace),
        frame: path_field(raw.frame),
        pane: raw.pane.map(|p| clean(&p, 80)).filter(|p| !p.is_empty()),
    })
}

/// The lanes in `dir`, newest first. A missing folder is no lanes.
pub fn read(dir: &Path) -> Vec<Lane> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    read_at(dir, now)
}

fn read_at(dir: &Path, now: u64) -> Vec<Lane> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut lanes: Vec<Lane> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        // Not a link, not large: `symlink_metadata` does not follow one to somewhere else.
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() > MAX_FILE {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(raw) = serde_json::from_str::<Raw>(&text) else {
            continue;
        };
        if let Some(lane) = lane_from(raw, stem, now) {
            lanes.push(lane);
        }
    }
    lanes.sort_by(|a, b| b.started_at.cmp(&a.started_at).then(a.id.cmp(&b.id)));
    lanes.truncate(MAX_LANES);
    lanes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(dir: &Path, name: &str, body: &str) {
        fs::write(dir.join(name), body).unwrap();
    }

    #[test]
    fn a_missing_folder_is_no_lanes() {
        assert!(read_at(Path::new("/nonexistent/hq-lanes"), 1000).is_empty());
    }

    #[test]
    fn a_lane_file_is_read_and_the_id_is_the_file_name() {
        let d = tempfile::tempdir().unwrap();
        put(
            d.path(),
            "l-1.json",
            r#"{"id":"other","engine":"ekyuma","title":"Checkout","target":"http://localhost:3000/pay?token=abc","state":"running","step":"click Pay","steps_done":3,"steps_total":8,"started_at":900,"started_by":"helper:ab12","trace":"/tmp/t","frame":null,"pane":"h:ab12","unknown":1}"#,
        );
        let lanes = read_at(d.path(), 1000);
        assert_eq!(lanes.len(), 1);
        let l = &lanes[0];
        assert_eq!(l.id, "l-1");
        assert_eq!(l.engine, "ekyuma");
        assert_eq!(l.target, "http://localhost:3000");
        assert_eq!(l.steps_total, Some(8));
        assert_eq!(l.started_by, "helper:ab12");
        assert_eq!(l.trace.as_deref(), Some("/tmp/t"));
        assert_eq!(l.frame, None);
    }

    #[test]
    fn a_target_keeps_only_its_origin() {
        assert_eq!(
            origin("https://user:pw@example.com:8443/a?b=c#d"),
            "https://example.com:8443"
        );
        assert_eq!(origin("file:///etc/passwd"), "");
        assert_eq!(origin("javascript:alert(1)"), "");
        assert_eq!(origin("example.com"), "");
    }

    #[test]
    fn junk_is_skipped_and_never_an_error() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "bad.json", "{not json");
        put(d.path(), "state.json", r#"{"state":"exploded"}"#);
        put(d.path(), "note.txt", r#"{"state":"running"}"#);
        put(
            d.path(),
            "huge.json",
            &format!(r#"{{"state":"running","title":"{}"}}"#, "x".repeat(20_000)),
        );
        assert!(read_at(d.path(), 1000).is_empty());
    }

    #[test]
    fn text_is_cut_and_control_characters_dropped() {
        let d = tempfile::tempdir().unwrap();
        let long = "a".repeat(500);
        put(
            d.path(),
            "l.json",
            &format!(
                r#"{{"state":"waiting","title":"{long}","step":"one\u001b[31m two","engine":"something","started_by":"root"}}"#
            ),
        );
        let l = &read_at(d.path(), 1000)[0];
        assert_eq!(l.title.chars().count(), 100);
        assert_eq!(l.step, "one[31m two");
        assert_eq!(l.engine, "chromium");
        assert_eq!(l.started_by, "hq");
    }

    #[test]
    fn a_relative_path_is_not_kept() {
        let d = tempfile::tempdir().unwrap();
        put(
            d.path(),
            "l.json",
            r#"{"state":"passed","ended_at":990,"trace":"../x","frame":"/tmp/f.png"}"#,
        );
        let l = &read_at(d.path(), 1000)[0];
        assert_eq!(l.trace, None);
        assert_eq!(l.frame.as_deref(), Some("/tmp/f.png"));
    }

    #[test]
    fn an_old_ended_lane_is_left_out_and_a_running_one_never_ends() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "old.json", r#"{"state":"failed","ended_at":10}"#);
        put(
            d.path(),
            "run.json",
            r#"{"state":"running","ended_at":10,"started_at":5}"#,
        );
        let lanes = read_at(d.path(), 10 + KEEP_ENDED_SECS + 1);
        assert_eq!(lanes.len(), 1);
        assert_eq!(lanes[0].id, "run");
        assert_eq!(lanes[0].ended_at, None);
    }

    #[test]
    fn newest_first_and_capped() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..40 {
            put(
                d.path(),
                &format!("l{i:02}.json"),
                &format!(r#"{{"state":"running","started_at":{i}}}"#),
            );
        }
        let lanes = read_at(d.path(), 1000);
        assert_eq!(lanes.len(), MAX_LANES);
        assert_eq!(lanes[0].id, "l39");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_not_followed() {
        let d = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        put(other.path(), "x.json", r#"{"state":"running"}"#);
        std::os::unix::fs::symlink(other.path().join("x.json"), d.path().join("l.json")).unwrap();
        assert!(read_at(d.path(), 1000).is_empty());
    }
}
