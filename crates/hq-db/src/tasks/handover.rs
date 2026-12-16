//! The handover packet and the audit rows behind `harness_session_handover`.
//!
//! The packet is what the next session needs to continue the work without asking: where the
//! branch stands, what is done, what is left, what not to try again. It is stored on the task
//! checkpoint the outgoing session leaves, as data from another session and never as an
//! instruction. The audit rows (`task_handovers`) and the last clean look at a checkout
//! (`session_heartbeats`) feed the guardrails: at most two automatic hand-overs per task per hour,
//! and a stop for review when two different harnesses hit the same error.

use super::checkpoints::{Checkpoint, TaskCheckpoint};
use super::*;
use sha2::{Digest, Sha256};

/// Longest text kept in one packet field.
const MAX_FIELD_CHARS: usize = 1000;
/// Most entries kept in a packet list.
const MAX_LIST: usize = 30;

/// Why a handover happened.
pub const REASONS: &[&str] = &[
    "manual",
    "lane_failure",
    "quota",
    "auth",
    "stalled",
    "host_lost",
    "owner_request",
];

/// The structured packet. Every field is plain data; a missing one reads as unknown, never as an
/// instruction to guess.
#[derive(Debug, Clone, Default, PartialEq, Serialize, serde::Deserialize)]
pub struct HandoverPacket {
    pub from_session: String,
    pub from_host: String,
    pub from_harness: String,
    pub reason: String,
    pub repo: Option<String>,
    pub branch: Option<String>,
    pub head_sha: Option<String>,
    pub pr_url: Option<String>,
    /// What the outgoing checkout held that was not pushed: `{files, ahead, wip_commit}`.
    pub dirty_state: DirtyState,
    pub completed: Vec<String>,
    pub remaining_acceptance: Vec<String>,
    pub files_touched: Vec<String>,
    pub last_verification: Option<String>,
    pub do_not_repeat: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct DirtyState {
    /// Files that differed from the last commit when the outgoing session was looked at.
    pub files: u32,
    /// Commits not on the remote branch.
    pub ahead: u32,
    /// The safety commit HQ made of those files, if it made one.
    pub wip_commit: Option<String>,
}

fn clip(text: &str) -> String {
    text.chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .take(MAX_FIELD_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

fn clip_list(items: &[String]) -> Vec<String> {
    items
        .iter()
        .map(|i| clip(i))
        .filter(|i| !i.is_empty())
        .take(MAX_LIST)
        .collect()
}

impl HandoverPacket {
    /// The packet with every text field cleaned and cut, as it is stored.
    pub fn cleaned(&self) -> HandoverPacket {
        let opt = |o: &Option<String>| o.as_deref().map(clip).filter(|s| !s.is_empty());
        HandoverPacket {
            from_session: clip(&self.from_session),
            from_host: clip(&self.from_host),
            from_harness: clip(&self.from_harness),
            reason: clip(&self.reason),
            repo: opt(&self.repo),
            branch: opt(&self.branch),
            head_sha: opt(&self.head_sha),
            pr_url: opt(&self.pr_url),
            dirty_state: DirtyState {
                wip_commit: opt(&self.dirty_state.wip_commit),
                ..self.dirty_state.clone()
            },
            completed: clip_list(&self.completed),
            remaining_acceptance: clip_list(&self.remaining_acceptance),
            files_touched: clip_list(&self.files_touched),
            last_verification: opt(&self.last_verification),
            do_not_repeat: clip_list(&self.do_not_repeat),
        }
    }

    fn summary(&self) -> String {
        let place = match (&self.branch, &self.head_sha) {
            (Some(b), Some(s)) => format!(" on {b} at {}", &s[..s.len().min(12)]),
            (Some(b), None) => format!(" on {b}"),
            _ => String::new(),
        };
        format!(
            "Handover from {} ({}): {}{place}. {} done, {} left.",
            self.from_harness,
            self.from_session,
            self.reason,
            self.completed.len(),
            self.remaining_acceptance.len()
        )
    }
}

/// Records the packet as a checkpoint of `task_ref`, written by `actor` (the outgoing session's
/// work session, if it holds a lease).
pub fn add_handover_checkpoint(
    conn: &Connection,
    task_ref: &str,
    work_session_id: Option<&str>,
    actor: &str,
    packet: &HandoverPacket,
) -> Result<TaskCheckpoint> {
    let packet = packet.cleaned();
    let next = packet
        .remaining_acceptance
        .first()
        .cloned()
        .unwrap_or_else(|| "Check the acceptance lines against the branch.".into());
    let cp = super::add_checkpoint(
        conn,
        task_ref,
        work_session_id,
        actor,
        &Checkpoint {
            summary: packet.summary(),
            next_step: next,
            open_questions: String::new(),
            files: packet.files_touched.clone(),
            suggested_skills: Vec::new(),
        },
    )?;
    conn.execute(
        "UPDATE task_checkpoints SET handover_packet = ?1 WHERE id = ?2",
        params![serde_json::to_string(&packet)?, cp.id],
    )?;
    Ok(cp)
}

/// The newest packet stored on a task, with the checkpoint id it rides on.
pub fn latest_handover_packet(
    conn: &Connection,
    task_ref: &str,
) -> Result<Option<(i64, HandoverPacket)>> {
    let Some(task) = get_task(conn, task_ref)? else {
        return Ok(None);
    };
    let found: Option<(i64, String)> = conn
        .query_row(
            "SELECT id, handover_packet FROM task_checkpoints
             WHERE task_id = ?1 AND handover_packet IS NOT NULL ORDER BY id DESC LIMIT 1",
            params![task.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(found.and_then(|(id, json)| serde_json::from_str(&json).ok().map(|p| (id, p))))
}

/// The packet stored on one checkpoint, if it has one.
pub fn handover_packet_of(conn: &Connection, checkpoint_id: i64) -> Result<Option<HandoverPacket>> {
    let json: Option<String> = conn
        .query_row(
            "SELECT handover_packet FROM task_checkpoints WHERE id = ?1",
            params![checkpoint_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    Ok(json.and_then(|j| serde_json::from_str(&j).ok()))
}

/// What a handover attempt came to, as stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Moved,
    /// Paused: waiting on the laptop to come back.
    Paused,
    /// Stopped for the owner to read (the same error twice, on two harnesses).
    Review,
    /// Too many automatic hops: the task is blocked.
    Blocked,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Moved => "moved",
            Outcome::Paused => "paused",
            Outcome::Review => "review",
            Outcome::Blocked => "blocked",
        }
    }
}

pub struct NewHandover<'a> {
    pub task_id: &'a str,
    pub from_session: &'a str,
    pub to_session: Option<&'a str>,
    pub from_harness: &'a str,
    pub to_harness: Option<&'a str>,
    pub path: &'a str,
    /// `manual` or `auto`.
    pub trigger: &'a str,
    pub outcome: Outcome,
    /// A hash from [`error_signature`].
    pub error_sig: Option<&'a str>,
    pub at: i64,
}

pub fn record_handover(conn: &Connection, h: &NewHandover<'_>) -> Result<i64> {
    conn.execute(
        "INSERT INTO task_handovers (task_id, from_session, to_session, from_harness, to_harness,
            path, trigger_kind, outcome, error_sig, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            h.task_id,
            h.from_session,
            h.to_session,
            h.from_harness,
            h.to_harness,
            h.path,
            h.trigger,
            h.outcome.as_str(),
            h.error_sig,
            h.at
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Automatic hand-overs that moved work on `task_id` since `since` (unix seconds).
pub fn automatic_moves_since(conn: &Connection, task_id: &str, since: i64) -> Result<u32> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM task_handovers
         WHERE task_id = ?1 AND trigger_kind = 'auto' AND outcome = 'moved' AND created_at >= ?2",
        params![task_id, since],
        |r| r.get::<_, u32>(0),
    )?)
}

/// Whether a harness other than `harness` already left `sig` on this task: the same error on two
/// different harnesses means the work, not the lane, is the problem.
pub fn same_error_elsewhere(
    conn: &Connection,
    task_id: &str,
    harness: &str,
    sig: &str,
) -> Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM task_handovers
         WHERE task_id = ?1 AND error_sig = ?2 AND from_harness <> ?3",
        params![task_id, sig, harness],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// Whether `session_id` has already been handed over (`outcome = 'moved'`).
pub fn was_handed_over(conn: &Connection, session_id: &str) -> Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM task_handovers WHERE from_session = ?1 AND outcome = 'moved'",
        params![session_id],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// How many handovers the task has had, newest first, for the audit view.
pub fn list_handovers(conn: &Connection, task_id: &str) -> Result<Vec<serde_json::Value>> {
    let mut stmt = conn.prepare(
        "SELECT from_session, to_session, from_harness, to_harness, path, trigger_kind, outcome,
                created_at
         FROM task_handovers WHERE task_id = ?1 ORDER BY id DESC LIMIT 50",
    )?;
    let rows = stmt.query_map(params![task_id], |r| {
        Ok(serde_json::json!({
            "from_session": r.get::<_, String>(0)?,
            "to_session": r.get::<_, Option<String>>(1)?,
            "from_harness": r.get::<_, String>(2)?,
            "to_harness": r.get::<_, Option<String>>(3)?,
            "path": r.get::<_, String>(4)?,
            "trigger": r.get::<_, String>(5)?,
            "outcome": r.get::<_, String>(6)?,
            "at": r.get::<_, i64>(7)?,
        }))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// A stable hash of an error text, for telling "the same error" apart without storing what the
/// agent printed. Case, runs of whitespace, hex ids and numbers do not change it.
pub fn error_signature(text: &str) -> String {
    let mut norm = String::new();
    let mut last_space = true;
    for word in text.split_whitespace() {
        let word = word.to_lowercase();
        let word: String = if word.chars().any(|c| c.is_ascii_digit()) {
            "#".into()
        } else {
            word
        };
        if !last_space {
            norm.push(' ');
        }
        norm.push_str(&word);
        last_space = false;
    }
    let digest = Sha256::digest(norm.as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// A look at a helper's checkout while its computer was reachable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heartbeat {
    pub session_id: String,
    pub branch: Option<String>,
    pub head_sha: String,
    pub dirty_files: u32,
    pub ahead: u32,
    pub seen_at: i64,
}

impl Heartbeat {
    /// Nothing unpushed or uncommitted: another computer can pick up from the pushed branch.
    pub fn is_clean(&self) -> bool {
        self.dirty_files == 0 && self.ahead == 0
    }
}

pub fn record_heartbeat(conn: &Connection, h: &Heartbeat) -> Result<()> {
    conn.execute(
        "INSERT INTO session_heartbeats (session_id, branch, head_sha, dirty_files, ahead, seen_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(session_id) DO UPDATE SET branch = ?2, head_sha = ?3, dirty_files = ?4,
            ahead = ?5, seen_at = ?6",
        params![
            h.session_id,
            h.branch,
            h.head_sha,
            h.dirty_files,
            h.ahead,
            h.seen_at
        ],
    )?;
    Ok(())
}

pub fn last_heartbeat(conn: &Connection, session_id: &str) -> Result<Option<Heartbeat>> {
    Ok(conn
        .query_row(
            "SELECT session_id, branch, head_sha, dirty_files, ahead, seen_at
             FROM session_heartbeats WHERE session_id = ?1",
            params![session_id],
            |r| {
                Ok(Heartbeat {
                    session_id: r.get(0)?,
                    branch: r.get(1)?,
                    head_sha: r.get(2)?,
                    dirty_files: r.get(3)?,
                    ahead: r.get(4)?,
                    seen_at: r.get(5)?,
                })
            },
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{make, setup};
    use super::*;

    fn packet() -> HandoverPacket {
        HandoverPacket {
            from_session: "hs-claude-code-1".into(),
            from_host: "laptop".into(),
            from_harness: "claude-code".into(),
            reason: "quota".into(),
            repo: Some("example/app".into()),
            branch: Some("hq/tk-1".into()),
            head_sha: Some("abc123def4567".into()),
            pr_url: Some("https://github.com/example/app/pull/7".into()),
            dirty_state: DirtyState {
                files: 2,
                ahead: 1,
                wip_commit: Some("def456".into()),
            },
            completed: vec!["parser".into()],
            remaining_acceptance: vec!["tests pass".into(), "docs".into()],
            files_touched: vec!["src/lib.rs".into()],
            last_verification: Some("cargo test: 3 failed".into()),
            do_not_repeat: vec!["do not bump the dependency".into()],
        }
    }

    #[test]
    fn a_packet_rides_on_the_checkpoint_and_reads_back_whole() {
        let (db, init) = setup();
        let id = make(&db, "tk-1", &init, None).unwrap().id;
        let cp = db
            .with_conn(|c| add_handover_checkpoint(c, &id, None, "hq", &packet()))
            .unwrap();
        let (cp_id, got) = db
            .with_conn(|c| latest_handover_packet(c, &id))
            .unwrap()
            .unwrap();
        assert_eq!(cp_id, cp.id);
        assert_eq!(got, packet());
        assert!(cp.summary.contains("Handover from claude-code"));
        assert_eq!(cp.next_step, "tests pass");
        assert_eq!(cp.files, ["src/lib.rs"]);
        let same = db
            .with_conn(|c| handover_packet_of(c, cp.id))
            .unwrap()
            .unwrap();
        assert_eq!(same.pr_url, packet().pr_url);
    }

    #[test]
    fn an_ordinary_checkpoint_has_no_packet() {
        let (db, init) = setup();
        let id = make(&db, "tk-1", &init, None).unwrap().id;
        db.with_conn(|c| {
            add_checkpoint(
                c,
                &id,
                None,
                "someone",
                &Checkpoint {
                    summary: "half way".into(),
                    ..Default::default()
                },
            )
        })
        .unwrap();
        assert!(
            db.with_conn(|c| latest_handover_packet(c, &id))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn only_automatic_moves_inside_the_window_count() {
        let (db, _) = setup();
        let rec = |trigger: &str, outcome, at| {
            db.with_conn(|c| {
                record_handover(
                    c,
                    &NewHandover {
                        task_id: "t1",
                        from_session: "a",
                        to_session: Some("b"),
                        from_harness: "x",
                        to_harness: Some("y"),
                        path: "same_host",
                        trigger,
                        outcome,
                        error_sig: None,
                        at,
                    },
                )
            })
            .unwrap();
        };
        rec("auto", Outcome::Moved, 1_000);
        rec("auto", Outcome::Moved, 5_000);
        rec("manual", Outcome::Moved, 5_000);
        rec("auto", Outcome::Blocked, 5_000);
        let n = |since| {
            db.with_conn(|c| automatic_moves_since(c, "t1", since))
                .unwrap()
        };
        assert_eq!(n(4_000), 1);
        assert_eq!(n(0), 2);
    }

    #[test]
    fn the_same_error_text_hashes_alike_whatever_its_numbers_or_spacing() {
        let a = error_signature("error[E0425]: cannot find value `x`  at line 12");
        let b = error_signature("Error[E0425]: cannot find value `x` at line 99");
        let c = error_signature("error: linker `cc` not found");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.len(), 16);
    }

    #[test]
    fn an_error_seen_on_another_harness_is_found_and_one_on_the_same_is_not() {
        let (db, _) = setup();
        db.with_conn(|c| {
            record_handover(
                c,
                &NewHandover {
                    task_id: "t1",
                    from_session: "a",
                    to_session: Some("b"),
                    from_harness: "codex",
                    to_harness: Some("cursor"),
                    path: "same_host",
                    trigger: "auto",
                    outcome: Outcome::Moved,
                    error_sig: Some("abc"),
                    at: 10,
                },
            )
        })
        .unwrap();
        let seen = |h, s| {
            db.with_conn(|c| same_error_elsewhere(c, "t1", h, s))
                .unwrap()
        };
        assert!(seen("cursor", "abc"));
        assert!(!seen("codex", "abc"));
        assert!(!seen("cursor", "zzz"));
    }

    #[test]
    fn a_heartbeat_is_clean_only_with_nothing_dirty_and_nothing_ahead() {
        let (db, _) = setup();
        let beat = |dirty, ahead| Heartbeat {
            session_id: "s".into(),
            branch: Some("hq/x".into()),
            head_sha: "abc".into(),
            dirty_files: dirty,
            ahead,
            seen_at: 1,
        };
        for (d, a, clean) in [(0, 0, true), (1, 0, false), (0, 2, false)] {
            db.with_conn(|c| record_heartbeat(c, &beat(d, a))).unwrap();
            let got = db.with_conn(|c| last_heartbeat(c, "s")).unwrap().unwrap();
            assert_eq!(got.is_clean(), clean, "dirty {d} ahead {a}");
        }
        assert!(
            db.with_conn(|c| last_heartbeat(c, "none"))
                .unwrap()
                .is_none()
        );
    }
}
