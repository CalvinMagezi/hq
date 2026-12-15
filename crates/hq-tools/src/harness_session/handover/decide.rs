//! The decision, with no side effects: given what is known about the outgoing session, the cause
//! and the task's recent history, should work move, and how? The code decides, never a model.

use std::fmt;

/// An hour, in seconds: the window the automatic-hop cap counts in.
pub const HOP_WINDOW_SECS: i64 = 3600;
/// Automatic hand-overs allowed per task inside the window.
pub const MAX_AUTO_HOPS: u32 = 2;
/// How long a computer may be gone before its work is handed over without being asked.
pub const DEFAULT_GRACE_SECS: i64 = 300;

/// The four ways work moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Path {
    /// One helper to another on the same computer: same branch, same worktree.
    SameHost,
    /// A helper on the owner's computer to `hq-edge`.
    LaptopToEdge,
    /// `hq-edge` back to a helper on the owner's computer, in a fresh worktree.
    EdgeToLaptop,
}

impl Path {
    pub fn as_str(self) -> &'static str {
        match self {
            Path::SameHost => "same_host",
            Path::LaptopToEdge => "laptop_to_edge",
            Path::EdgeToLaptop => "edge_to_laptop",
        }
    }

    /// The path from where the outgoing session runs to where the next one will.
    pub fn between(from_harness: &str, to_harness: &str) -> Path {
        match (from_harness == super::EDGE, to_harness == super::EDGE) {
            (false, true) => Path::LaptopToEdge,
            (true, false) => Path::EdgeToLaptop,
            _ => Path::SameHost,
        }
    }
}

/// Why the work is moving.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    /// The owner (or the lead) asked for it.
    Manual,
    /// The owner (or a lead) asked for it and named why (`quota`, `auth`, `stalled`) or the error
    /// the outgoing helper hit. It is still a hand-run request, so it is never counted toward the
    /// automatic cap or stopped by it; `sig` still feeds the same-error rule.
    Requested { kind: String, sig: Option<String> },
    /// The lane failed: its sign-in, a limit, or it stalled. `sig` is the hash of its error.
    LaneFailure { kind: String, sig: Option<String> },
    /// The outgoing session's computer has been unreachable for `lost_for` seconds.
    HostLost { lost_for: i64 },
}

impl Cause {
    pub fn is_automatic(&self) -> bool {
        matches!(self, Cause::LaneFailure { .. } | Cause::HostLost { .. })
    }

    pub fn reason(&self) -> String {
        match self {
            Cause::Manual => "manual".into(),
            Cause::Requested { kind, .. } | Cause::LaneFailure { kind, .. } => kind.clone(),
            Cause::HostLost { .. } => "host_lost".into(),
        }
    }

    pub fn error_sig(&self) -> Option<&str> {
        match self {
            Cause::Requested { sig, .. } | Cause::LaneFailure { sig, .. } => sig.as_deref(),
            _ => None,
        }
    }
}

/// What a look at the outgoing checkout found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    pub head_sha: String,
    pub dirty_files: u32,
    /// Commits not yet on the remote branch.
    pub ahead: u32,
    /// Whether the branch exists on the remote at all.
    pub pushed: bool,
}

impl Checkout {
    pub fn is_clean_and_pushed(&self) -> bool {
        self.dirty_files == 0 && self.ahead == 0 && self.pushed
    }
}

/// Everything the decision reads.
#[derive(Debug, Clone)]
pub struct Input {
    pub path: Path,
    pub cause: Cause,
    /// The live look at the outgoing checkout; `None` when its computer cannot be reached (or, for
    /// `hq-edge`, when nothing was pushed yet).
    pub checkout: Option<Checkout>,
    /// The last clean look, taken while the computer was reachable.
    pub heartbeat: Option<hq_db::tasks::Heartbeat>,
    pub grace_secs: i64,
    /// Automatic hand-overs that moved this task in the last hour.
    pub auto_hops_last_hour: u32,
    /// Another harness already left this very error on this task.
    pub same_error_elsewhere: bool,
    /// For `EdgeToLaptop`: the edge session has pushed its branch.
    pub edge_pushed: bool,
}

/// What to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Move the work. `wip_commit`: commit what is dirty first. `push`: push the branch first.
    /// `head_sha` is the commit the next session starts at when it is already known (a clean
    /// heartbeat), else it is read after the commit and push.
    Go {
        wip_commit: bool,
        push: bool,
        head_sha: Option<String>,
    },
    /// Leave everything where it is and wait for the computer to come back.
    Pause { waiting_on: String, why: String },
    /// Mark the task blocked: too many automatic hops.
    Block(String),
    /// Stop and ask the owner to read it.
    Review(String),
    /// Do nothing now (not yet, or not possible); the reason in a few words.
    Wait(String),
}

impl fmt::Display for Decision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Decision::Go { .. } => write!(f, "go"),
            Decision::Pause { why, .. } | Decision::Block(why) => write!(f, "{why}"),
            Decision::Review(why) | Decision::Wait(why) => write!(f, "{why}"),
        }
    }
}

pub fn decide(i: &Input) -> Decision {
    // The same error on two harnesses is the work's problem, not the lane's, whoever asked.
    if i.same_error_elsewhere {
        return Decision::Review(
            "two different helpers hit the same error on this task, so a third would too; it needs a person to read it".into(),
        );
    }
    if i.cause.is_automatic() && i.auto_hops_last_hour >= MAX_AUTO_HOPS {
        return Decision::Block(format!(
            "this task was handed over automatically {} times in the last hour, so HQ stopped passing it on",
            i.auto_hops_last_hour
        ));
    }
    match i.path {
        Path::EdgeToLaptop => match i.edge_pushed {
            true => Decision::Go {
                wip_commit: false,
                push: false,
                head_sha: i
                    .checkout
                    .as_ref()
                    .map(|c| c.head_sha.clone())
                    .filter(|s| !s.is_empty()),
            },
            false => Decision::Wait(
                "hq-edge has pushed nothing yet, so there is no branch to hand over".into(),
            ),
        },
        Path::SameHost => match &i.checkout {
            Some(c) => Decision::Go {
                wip_commit: c.dirty_files > 0,
                push: false,
                head_sha: None,
            },
            None => Decision::Wait("the outgoing checkout could not be read".into()),
        },
        Path::LaptopToEdge => match (&i.cause, &i.checkout) {
            (Cause::HostLost { lost_for }, _) if *lost_for < i.grace_secs => {
                Decision::Wait(format!(
                    "the computer has been gone {lost_for}s; HQ waits {}s before moving the work",
                    i.grace_secs
                ))
            }
            (Cause::HostLost { .. }, _) => sudden(i),
            (_, Some(c)) => Decision::Go {
                wip_commit: c.dirty_files > 0,
                push: c.dirty_files > 0 || c.ahead > 0 || !c.pushed,
                head_sha: None,
            },
            (_, None) => sudden(i),
        },
    }
}

/// The computer cannot be reached: go on only from a state the remote already holds.
fn sudden(i: &Input) -> Decision {
    match &i.heartbeat {
        Some(h) if h.is_clean() && !h.head_sha.is_empty() => Decision::Go {
            wip_commit: false,
            push: false,
            head_sha: Some(h.head_sha.clone()),
        },
        Some(h) => Decision::Pause {
            waiting_on: "laptop reconnect".into(),
            why: format!(
                "the computer dropped off with {} uncommitted file(s) and {} unpushed commit(s); handing over now would fork the history, so the work waits for it to come back",
                h.dirty_files, h.ahead
            ),
        },
        None => Decision::Pause {
            waiting_on: "laptop reconnect".into(),
            why: "the computer dropped off and HQ never saw its checkout clean and pushed, so the work waits for it to come back".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::tasks::Heartbeat;

    fn input(path: Path, cause: Cause) -> Input {
        Input {
            path,
            cause,
            checkout: None,
            heartbeat: None,
            grace_secs: 300,
            auto_hops_last_hour: 0,
            same_error_elsewhere: false,
            edge_pushed: false,
        }
    }

    fn checkout(dirty: u32, ahead: u32, pushed: bool) -> Checkout {
        Checkout {
            head_sha: "abc1234".into(),
            dirty_files: dirty,
            ahead,
            pushed,
        }
    }

    fn beat(dirty: u32, ahead: u32) -> Heartbeat {
        Heartbeat {
            session_id: "s".into(),
            branch: Some("hq/x".into()),
            head_sha: "feed123".into(),
            dirty_files: dirty,
            ahead,
            seen_at: 0,
        }
    }

    fn quota() -> Cause {
        Cause::LaneFailure {
            kind: "quota".into(),
            sig: None,
        }
    }

    #[test]
    fn the_path_follows_which_side_is_the_edge() {
        assert_eq!(Path::between("claude-code", "codex"), Path::SameHost);
        assert_eq!(Path::between("claude-code", "hq-edge"), Path::LaptopToEdge);
        assert_eq!(Path::between("hq-edge", "claude-code"), Path::EdgeToLaptop);
    }

    #[test]
    fn a_dirty_same_host_handover_commits_first_and_never_pushes() {
        let mut i = input(Path::SameHost, quota());
        i.checkout = Some(checkout(3, 0, false));
        assert_eq!(
            decide(&i),
            Decision::Go {
                wip_commit: true,
                push: false,
                head_sha: None
            }
        );
        i.checkout = Some(checkout(0, 0, false));
        assert!(matches!(
            decide(&i),
            Decision::Go {
                wip_commit: false,
                ..
            }
        ));
    }

    #[test]
    fn a_graceful_laptop_to_edge_commits_what_is_dirty_and_pushes_what_is_ahead() {
        let mut i = input(Path::LaptopToEdge, Cause::Manual);
        i.checkout = Some(checkout(2, 0, true));
        assert_eq!(
            decide(&i),
            Decision::Go {
                wip_commit: true,
                push: true,
                head_sha: None
            }
        );
        i.checkout = Some(checkout(0, 1, true));
        assert_eq!(
            decide(&i),
            Decision::Go {
                wip_commit: false,
                push: true,
                head_sha: None
            }
        );
        i.checkout = Some(checkout(0, 0, true));
        assert_eq!(
            decide(&i),
            Decision::Go {
                wip_commit: false,
                push: false,
                head_sha: None
            }
        );
    }

    #[test]
    fn a_sudden_disconnect_inside_the_grace_window_waits() {
        let i = input(Path::LaptopToEdge, Cause::HostLost { lost_for: 60 });
        assert!(matches!(decide(&i), Decision::Wait(_)));
    }

    #[test]
    fn a_sudden_disconnect_after_a_clean_pushed_heartbeat_hands_over_at_its_commit() {
        let mut i = input(Path::LaptopToEdge, Cause::HostLost { lost_for: 900 });
        i.heartbeat = Some(beat(0, 0));
        assert_eq!(
            decide(&i),
            Decision::Go {
                wip_commit: false,
                push: false,
                head_sha: Some("feed123".into())
            }
        );
    }

    #[test]
    fn a_sudden_disconnect_with_unpushed_work_pauses_and_does_not_hand_over() {
        for (dirty, ahead) in [(2, 0), (0, 1), (3, 2)] {
            let mut i = input(Path::LaptopToEdge, Cause::HostLost { lost_for: 900 });
            i.heartbeat = Some(beat(dirty, ahead));
            match decide(&i) {
                Decision::Pause { waiting_on, .. } => assert_eq!(waiting_on, "laptop reconnect"),
                other => panic!("dirty {dirty} ahead {ahead}: {other:?}"),
            }
        }
        // Never having seen it clean is the same as not knowing.
        let i = input(Path::LaptopToEdge, Cause::HostLost { lost_for: 900 });
        assert!(matches!(decide(&i), Decision::Pause { .. }));
    }

    #[test]
    fn edge_to_laptop_needs_a_pushed_branch() {
        let mut i = input(Path::EdgeToLaptop, quota());
        i.checkout = Some(checkout(0, 0, true));
        assert!(matches!(decide(&i), Decision::Wait(_)));
        i.edge_pushed = true;
        assert_eq!(
            decide(&i),
            Decision::Go {
                wip_commit: false,
                push: false,
                head_sha: Some("abc1234".into())
            }
        );
    }

    #[test]
    fn a_third_automatic_hop_in_an_hour_blocks_but_a_manual_one_does_not() {
        let mut i = input(Path::SameHost, quota());
        i.checkout = Some(checkout(0, 0, true));
        i.auto_hops_last_hour = 1;
        assert!(matches!(decide(&i), Decision::Go { .. }));
        i.auto_hops_last_hour = 2;
        assert!(matches!(decide(&i), Decision::Block(_)));
        i.cause = Cause::Manual;
        assert!(matches!(decide(&i), Decision::Go { .. }));
    }

    #[test]
    fn the_same_error_on_two_harnesses_stops_for_review_even_when_asked_by_hand() {
        let mut i = input(Path::SameHost, Cause::Manual);
        i.checkout = Some(checkout(0, 0, true));
        i.same_error_elsewhere = true;
        assert!(matches!(decide(&i), Decision::Review(_)));
    }

    #[test]
    fn a_hand_run_request_naming_a_reason_is_never_counted_or_capped_as_automatic() {
        let cause = Cause::Requested {
            kind: "quota".into(),
            sig: Some("abc".into()),
        };
        assert!(!cause.is_automatic());
        assert_eq!(cause.reason(), "quota");
        assert_eq!(cause.error_sig(), Some("abc"));
        let mut i = input(Path::SameHost, cause);
        i.checkout = Some(checkout(0, 0, true));
        i.auto_hops_last_hour = MAX_AUTO_HOPS + 3;
        assert!(
            matches!(decide(&i), Decision::Go { .. }),
            "{:?}",
            decide(&i)
        );
        i.cause = Cause::LaneFailure {
            kind: "quota".into(),
            sig: None,
        };
        assert!(matches!(decide(&i), Decision::Block(_)));
    }
}
