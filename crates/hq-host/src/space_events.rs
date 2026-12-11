//! Short-lived event log per space or repository (`<key>.events.jsonl`), per-reader cursors
//! (`<key>.cursor/<pane>`), and the one-line folded notice. The host writes only structured facts
//! it observed itself; nothing leaves the machine.

use crate::presence;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Most lines the event log keeps; past twice this it is cut back to this many.
pub const EVENTS_KEEP: usize = 200;
/// Maximum length of the folded one-line notice, in characters.
pub const MAX_FOLD_CHARS: usize = 300;
const FOLD_PREFIX: &str = "HQ space: ";
const FOLD_SUFFIX: &str = ". Run `hq space` for detail.";
const FOLD_SEP: &str = "; ";

/// One structured fact the host observed in a space or repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Joined {
        pane: String,
        agent: String,
        folder: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
    },
    Left {
        pane: String,
        agent: String,
    },
    Claimed {
        pane: String,
        agent: String,
        paths: Vec<String>,
        label: String,
    },
    Overlap {
        pane: String,
        agent: String,
        other_pane: String,
        other_agent: String,
        paths: Vec<String>,
    },
}

impl Event {
    pub fn pane(&self) -> &str {
        match self {
            Event::Joined { pane, .. }
            | Event::Left { pane, .. }
            | Event::Claimed { pane, .. }
            | Event::Overlap { pane, .. } => pane,
        }
    }

    pub fn agent(&self) -> &str {
        match self {
            Event::Joined { agent, .. }
            | Event::Left { agent, .. }
            | Event::Claimed { agent, .. }
            | Event::Overlap { agent, .. } => agent,
        }
    }

    /// Whether `reader_pane` should see this event. Overlaps stay visible to both sides, including
    /// the claimant that triggered them.
    pub fn visible_to(&self, reader_pane: Option<&str>) -> bool {
        let Some(me) = reader_pane else {
            return true;
        };
        match self {
            Event::Overlap { .. } => true,
            _ => self.pane() != me,
        }
    }
}

/// One line in `<key>.events.jsonl`, with a monotonically increasing sequence number and unix time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub seq: u64,
    pub at: i64,
    #[serde(flatten)]
    pub event: Event,
}

pub fn events_file(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{key}.events.jsonl"))
}

/// Sanitises a pane name for use as a cursor filename: ASCII alphanumerics, dash and underscore
/// only.
pub fn safe_pane_name(pane: &str) -> String {
    let clean: String = pane
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if clean.is_empty() {
        "unknown".to_string()
    } else {
        clean
    }
}

pub fn cursor_path(dir: &Path, key: &str, reader_pane: &str) -> PathBuf {
    dir.join(format!("{key}.cursor"))
        .join(safe_pane_name(reader_pane))
}

/// Reads the last sequence number a reader has seen, or 0 when no cursor exists yet.
pub fn read_cursor(dir: &Path, key: &str, reader_pane: &str) -> u64 {
    let Ok(text) = std::fs::read_to_string(cursor_path(dir, key, reader_pane)) else {
        return 0;
    };
    text.trim().parse().unwrap_or(0)
}

/// Saves the last sequence number a reader has seen.
pub fn write_cursor(dir: &Path, key: &str, reader_pane: &str, seq: u64) -> std::io::Result<()> {
    let path = cursor_path(dir, key, reader_pane);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, seq.to_string())
}

/// Reads every valid event line for `key`, in file order.
pub fn read_all(dir: &Path, key: &str) -> Vec<Entry> {
    let Ok(text) = std::fs::read_to_string(events_file(dir, key)) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str::<Entry>(line).ok())
        .collect()
}

/// Returns up to the last `limit` events for `key`, in chronological order.
pub fn read_recent(dir: &Path, key: &str, limit: usize) -> Vec<Entry> {
    if limit == 0 {
        return Vec::new();
    }
    let all = read_all(dir, key);
    let start = all.len().saturating_sub(limit);
    all[start..].to_vec()
}

/// Appends one or more events to `<dir>/<key>.events.jsonl` with monotonically increasing sequence
/// numbers, cutting the file back to [`EVENTS_KEEP`] when it grows past twice that.
pub fn append(dir: &Path, key: &str, at: i64, events: &[Event]) -> std::io::Result<u64> {
    if events.is_empty() {
        return Ok(0);
    }
    std::fs::create_dir_all(dir)?;
    let file = events_file(dir, key);
    let mut seq = last_seq(&file);
    let mut handle = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)?;
    for event in events {
        seq += 1;
        let entry = Entry {
            seq,
            at,
            event: event.clone(),
        };
        let mut line = serde_json::to_string(&entry).map_err(std::io::Error::other)?;
        line.push('\n');
        handle.write_all(line.as_bytes())?;
    }
    drop(handle);
    trim_if_needed(&file)?;
    Ok(seq)
}

fn last_seq(file: &Path) -> u64 {
    let Ok(text) = std::fs::read_to_string(file) else {
        return 0;
    };
    text.lines()
        .rev()
        .find_map(|line| serde_json::from_str::<Entry>(line).ok().map(|e| e.seq))
        .unwrap_or(0)
}

fn trim_if_needed(file: &Path) -> std::io::Result<()> {
    let text = std::fs::read_to_string(file)?;
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= EVENTS_KEEP * 2 {
        return Ok(());
    }
    let keep = lines[lines.len() - EVENTS_KEEP..].join("\n") + "\n";
    std::fs::write(file, keep)
}

/// Returns events after `cursor` for `key`, hiding the reader's own non-overlap events.
pub fn unseen(dir: &Path, key: &str, reader_pane: Option<&str>, cursor: u64) -> Vec<Entry> {
    read_all(dir, key)
        .into_iter()
        .filter(|e| e.seq > cursor && e.event.visible_to(reader_pane))
        .collect()
}

fn format_paths(paths: &[String]) -> String {
    paths
        .iter()
        .map(|p| p.chars().filter(|c| !c.is_control()).collect::<String>())
        .filter(|p| !p.is_empty())
        .map(|p| format!("`{}`", p.replace('`', "'")))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Formats one event as a short sanitised phrase with no terminal titles.
pub fn format_event(event: &Event) -> String {
    match event {
        Event::Joined {
            pane,
            agent,
            folder: _,
            branch,
        } => {
            let agent = presence::plain(agent);
            let pane = presence::plain(pane);
            let branch = branch
                .as_deref()
                .map(presence::plain)
                .filter(|b| !b.is_empty());
            match branch {
                Some(b) => format!("{agent} (pane {pane}) joined on branch {b}"),
                None => format!("{agent} (pane {pane}) joined"),
            }
        }
        Event::Left { pane, agent } => {
            format!("{} {} left", presence::plain(agent), presence::plain(pane))
        }
        Event::Claimed {
            pane,
            agent,
            paths,
            label,
        } => {
            let agent = presence::plain(agent);
            let pane = presence::plain(pane);
            let paths = format_paths(paths);
            let label = presence::plain(label);
            if label.is_empty() {
                format!("{agent} {pane} claimed {paths}")
            } else {
                format!("{agent} {pane} claimed {paths} ({label:?})")
            }
        }
        Event::Overlap {
            pane,
            agent,
            other_pane,
            other_agent,
            paths,
        } => {
            if other_pane == presence::UNATTRIBUTED_PANE {
                format!(
                    "overlap: {} {} and an agent in this space on {}",
                    presence::plain(agent),
                    presence::plain(pane),
                    format_paths(paths),
                )
            } else {
                format!(
                    "overlap: {} {} and {} {} on {}",
                    presence::plain(agent),
                    presence::plain(pane),
                    presence::plain(other_agent),
                    presence::plain(other_pane),
                    format_paths(paths),
                )
            }
        }
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum FoldKey<'a> {
    Presence(&'a str, &'a str),
    Claim(&'a str, &'a str),
    Overlap(&'a str, &'a str),
}

fn fold_key(event: &Event) -> FoldKey<'_> {
    match event {
        Event::Joined { pane, agent, .. } | Event::Left { pane, agent } => {
            FoldKey::Presence(pane, agent)
        }
        Event::Claimed { pane, agent, .. } => FoldKey::Claim(pane, agent),
        Event::Overlap {
            pane, other_pane, ..
        } => FoldKey::Overlap(pane, other_pane),
    }
}

/// Folds a slice of events into one line of at most [`MAX_FOLD_CHARS`] characters, newest first,
/// merging duplicates and cancelling a join followed by a leave for the same pane and agent.
pub fn fold(events: &[Entry], _now: i64) -> Option<String> {
    if events.is_empty() {
        return None;
    }
    let mut ordered: Vec<&Entry> = events.iter().collect();
    ordered.sort_by_key(|e| e.seq);

    let mut net: BTreeMap<FoldKey<'_>, &Entry> = BTreeMap::new();
    for entry in ordered {
        let key = fold_key(&entry.event);
        match (net.get(&key).map(|e| &e.event), &entry.event) {
            (Some(Event::Joined { .. }), Event::Left { .. }) => {
                net.remove(&key);
            }
            _ => {
                net.insert(key, entry);
            }
        }
    }
    if net.is_empty() {
        return None;
    }

    let mut kept: Vec<&Entry> = net.into_values().collect();
    kept.sort_by(|a, b| {
        b.seq
            .cmp(&a.seq)
            .then_with(|| a.event.pane().cmp(b.event.pane()))
    });

    let budget = MAX_FOLD_CHARS - FOLD_PREFIX.chars().count() - FOLD_SUFFIX.chars().count();
    let mut body = String::new();
    for entry in kept {
        let piece = format_event(&entry.event);
        if piece.is_empty() {
            continue;
        }
        if body.is_empty() {
            body = piece.chars().take(budget).collect();
            continue;
        }
        let needed = body.chars().count() + FOLD_SEP.chars().count() + piece.chars().count();
        if needed > budget {
            break;
        }
        body.push_str(FOLD_SEP);
        body.push_str(&piece);
    }
    if body.is_empty() {
        return None;
    }
    Some(format!("{FOLD_PREFIX}{body}{FOLD_SUFFIX}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(seq: u64, at: i64, pane: &str, agent: &str, branch: Option<&str>) -> Entry {
        Entry {
            seq,
            at,
            event: Event::Joined {
                pane: pane.into(),
                agent: agent.into(),
                folder: "/w/example-app".into(),
                branch: branch.map(str::to_string),
            },
        }
    }

    fn left(seq: u64, at: i64, pane: &str, agent: &str) -> Entry {
        Entry {
            seq,
            at,
            event: Event::Left {
                pane: pane.into(),
                agent: agent.into(),
            },
        }
    }

    #[test]
    fn append_increments_seq_and_bounds_log_size() {
        let dir = tempfile::tempdir().unwrap();
        let last = append(
            dir.path(),
            "r-abc",
            100,
            &[
                Event::Joined {
                    pane: "t1".into(),
                    agent: "claude".into(),
                    folder: "/w/example-app".into(),
                    branch: Some("main".into()),
                },
                Event::Left {
                    pane: "t1".into(),
                    agent: "claude".into(),
                },
            ],
        )
        .unwrap();
        assert_eq!(last, 2);
        let all = read_all(dir.path(), "r-abc");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].seq, 1);
        assert_eq!(all[1].seq, 2);

        for i in 0..(EVENTS_KEEP * 2 + 5) {
            append(
                dir.path(),
                "r-abc",
                200 + i as i64,
                &[Event::Left {
                    pane: format!("t{i}"),
                    agent: "codex".into(),
                }],
            )
            .unwrap();
        }
        let after = read_all(dir.path(), "r-abc");
        assert!(after.len() <= EVENTS_KEEP * 2);
        assert_eq!(after.last().unwrap().seq, (2 + EVENTS_KEEP * 2 + 5) as u64);
    }

    #[test]
    fn cursor_filters_unseen_excludes_self_and_sanitises_pane_names() {
        let dir = tempfile::tempdir().unwrap();
        append(
            dir.path(),
            "s1",
            100,
            &[
                Event::Joined {
                    pane: "t1".into(),
                    agent: "claude".into(),
                    folder: "/w/example-app".into(),
                    branch: None,
                },
                Event::Joined {
                    pane: "t2".into(),
                    agent: "codex".into(),
                    folder: "/w/example-app".into(),
                    branch: Some("main".into()),
                },
                Event::Left {
                    pane: "t3".into(),
                    agent: "gemini".into(),
                },
            ],
        )
        .unwrap();

        assert_eq!(read_cursor(dir.path(), "s1", "t1"), 0);
        let first = unseen(dir.path(), "s1", Some("t1"), 0);
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].event.pane(), "t2");
        assert_eq!(first[1].event.pane(), "t3");

        write_cursor(dir.path(), "s1", "t1", 2).unwrap();
        assert_eq!(read_cursor(dir.path(), "s1", "t1"), 2);
        let next = unseen(dir.path(), "s1", Some("t1"), 2);
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].seq, 3);

        // Path traversal characters are stripped from the cursor filename.
        assert_eq!(safe_pane_name("../bad/pane:1_a-b"), "badpane1_a-b");
        assert_eq!(safe_pane_name("///"), "unknown");
        write_cursor(dir.path(), "s1", "../escape", 9).unwrap();
        assert!(dir.path().join("s1.cursor").join("escape").exists());
    }

    #[test]
    fn fold_orders_newest_first_merges_duplicates_and_cancels_join_then_leave() {
        let events = vec![
            left(1, 100, "t2", "claude"),
            joined(2, 101, "t3", "gemini", Some("dev")),
            left(3, 102, "t3", "gemini"),
            joined(4, 103, "t4", "codex", Some("feat")),
            joined(5, 104, "t4", "codex", Some("main")),
        ];
        let line = fold(&events, 110).unwrap();
        assert_eq!(
            line,
            "HQ space: codex (pane t4) joined on branch main; claude t2 left. Run `hq space` for detail."
        );
        assert!(!line.contains("t3"));
        assert!(!line.contains('\n'));
    }

    #[test]
    fn fold_cancels_to_none_when_all_events_cancel() {
        let events = vec![
            joined(1, 100, "t1", "claude", Some("main")),
            left(2, 105, "t1", "claude"),
        ];
        assert!(fold(&events, 110).is_none());
        assert!(fold(&[], 110).is_none());
    }

    #[test]
    fn fold_caps_length_and_sanitises_control_chars() {
        let dirty = vec![joined(
            1,
            100,
            "t1\n\u{1b}[31m",
            "codex\r\t",
            Some("feat\n/inject"),
        )];
        let line = fold(&dirty, 110).unwrap();
        assert!(!line.contains('\n'));
        assert!(!line.contains('\r'));
        assert!(!line.contains('\u{1b}'));

        let many: Vec<Entry> = (1..=30)
            .map(|i| {
                joined(
                    i,
                    100 + i as i64,
                    &format!("pane-{i}"),
                    "codex",
                    Some("feature/long-branch-name"),
                )
            })
            .collect();
        let capped = fold(&many, 200).unwrap();
        assert!(capped.chars().count() <= MAX_FOLD_CHARS);
        assert!(capped.starts_with(FOLD_PREFIX));
        assert!(capped.ends_with(FOLD_SUFFIX));
        // Newest event appears first.
        assert!(capped.contains("pane-30"));
    }

    #[test]
    fn claimed_and_overlap_events_serialize_format_and_stay_visible_to_both_sides() {
        let dir = tempfile::tempdir().unwrap();
        append(
            dir.path(),
            "r-1",
            100,
            &[
                Event::Claimed {
                    pane: "t1".into(),
                    agent: "claude".into(),
                    paths: vec!["src/auth/**".into()],
                    label: "session\nrefresh".into(),
                },
                Event::Overlap {
                    pane: "t1".into(),
                    agent: "claude".into(),
                    other_pane: "t2".into(),
                    other_agent: "codex".into(),
                    paths: vec!["src/auth/login.rs".into()],
                },
            ],
        )
        .unwrap();

        let all = read_all(dir.path(), "r-1");
        assert_eq!(all.len(), 2);
        let claim_text = format_event(&all[0].event);
        assert_eq!(
            claim_text,
            "claude t1 claimed `src/auth/**` (\"sessionrefresh\")"
        );
        let overlap_text = format_event(&all[1].event);
        assert_eq!(
            overlap_text,
            "overlap: claude t1 and codex t2 on `src/auth/login.rs`"
        );

        // Claimant t1 does not see its own Claimed event, but does see the Overlap it caused.
        let t1_seen = unseen(dir.path(), "r-1", Some("t1"), 0);
        assert_eq!(t1_seen.len(), 1);
        assert!(matches!(t1_seen[0].event, Event::Overlap { .. }));

        // Other pane t2 sees both Claimed and Overlap.
        let t2_seen = unseen(dir.path(), "r-1", Some("t2"), 0);
        assert_eq!(t2_seen.len(), 2);
    }
}
