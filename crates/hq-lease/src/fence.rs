//! The fence: what a host or an edge does with the term an order carries. It keeps the highest term
//! it has ever seen and refuses an order from a lower one, so a leader that has lost its seat (a
//! sleeping phone waking up, a cable put back) cannot start or steer anything.

use crate::proto::Term;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

/// The methods a stale leader must not be able to call on a host: they start work, steer it, run a
/// command or act on the owner's phone. Reads and stopping things are left open on purpose.
pub fn is_fenced_method(method: &str) -> bool {
    matches!(
        method,
        "agent.spawn"
            | "agent.resume"
            | "agent.keep"
            | "agent.send_text"
            | "agent.paste"
            | "agent.prompt"
            | "agent.send_keys"
            | "agent.answer"
            | "host.exec"
            | "coder.open"
            | "coder.send"
            | "host.terminal_open"
            | "desktop.term_open"
            | "host.file_write"
            | "host.credential_clean"
            | "host.tool_run"
            | "host.clean_apply"
            | "host.ops_apply"
            | "host.restore_undo"
            | "screen.act"
            | "screen.app_act"
            | "screen.unlock"
            | "screen.phone_act"
            | "screen.phone_unlock"
            | "screen.phone_pair"
            | "screen.phone_restore"
            | "screen.phone_keep_out"
    ) || (method.starts_with("phone.") && method != "phone.status")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a newer hub leads (term {highest}); this order came from term {sent}")]
pub struct Stale {
    pub highest: Term,
    pub sent: Term,
}

/// The highest term seen, optionally kept in a file so a restart does not forget it.
pub struct TermFence {
    highest: AtomicU64,
    file: Option<PathBuf>,
}

impl TermFence {
    /// A fence that forgets on restart (tests, and callers that keep nothing).
    pub fn in_memory() -> Self {
        Self {
            highest: AtomicU64::new(0),
            file: None,
        }
    }

    /// A fence that reads its starting point from `path` and writes every rise back. A missing file
    /// is term 0; one that cannot be read is an error, never a quiet fall back to 0.
    pub fn open(path: impl Into<PathBuf>) -> std::io::Result<Self> {
        let path = path.into();
        let start = match std::fs::read_to_string(&path) {
            Ok(text) => text.trim().parse::<Term>().map_err(|_| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("{} does not hold a term", path.display()),
                )
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(e) => return Err(e),
        };
        Ok(Self {
            highest: AtomicU64::new(start),
            file: Some(path),
        })
    }

    pub fn highest(&self) -> Term {
        self.highest.load(Ordering::SeqCst)
    }

    /// Lets an order through, or says it is stale. An order with no term (an older hub, a person
    /// at the command line) is let through and changes nothing: the fence only holds hubs that
    /// speak terms. A term above the highest becomes the new highest, and is kept before the order
    /// runs.
    pub fn admit(&self, sent: Option<Term>) -> Result<(), Stale> {
        let Some(sent) = sent else { return Ok(()) };
        let before = self.highest.fetch_max(sent, Ordering::SeqCst);
        if sent < before {
            return Err(Stale {
                highest: before,
                sent,
            });
        }
        if sent > before
            && let Some(path) = &self.file
            && let Err(e) = crate::store::write_atomic(path, sent.to_string().as_bytes())
        {
            // The order still runs: the term is held in memory, and the next rise tries again. A
            // host that cannot write a small file has worse problems than a forgotten term.
            tracing::warn!("could not keep the hub term {sent}: {e}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lower_term_is_refused_and_the_same_or_a_higher_one_is_not() {
        let fence = TermFence::in_memory();
        assert!(fence.admit(Some(3)).is_ok());
        assert!(fence.admit(Some(3)).is_ok());
        assert!(fence.admit(Some(4)).is_ok());
        assert_eq!(
            fence.admit(Some(3)),
            Err(Stale {
                highest: 4,
                sent: 3
            })
        );
        assert_eq!(fence.highest(), 4);
    }

    #[test]
    fn an_order_with_no_term_passes_and_moves_nothing() {
        let fence = TermFence::in_memory();
        fence.admit(Some(2)).unwrap();
        assert!(fence.admit(None).is_ok());
        assert_eq!(fence.highest(), 2);
    }

    #[test]
    fn the_highest_term_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hub-term");
        let first = TermFence::open(&path).unwrap();
        first.admit(Some(7)).unwrap();
        let second = TermFence::open(&path).unwrap();
        assert_eq!(second.highest(), 7);
        assert!(second.admit(Some(6)).is_err());
    }

    #[test]
    fn a_term_file_that_is_garbage_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hub-term");
        std::fs::write(&path, "soon").unwrap();
        assert!(TermFence::open(&path).is_err());
    }

    #[test]
    fn the_fenced_methods_are_the_ones_that_start_or_steer_work() {
        for m in [
            "agent.spawn",
            "agent.send_text",
            "agent.keep",
            "host.exec",
            "screen.act",
            "screen.app_act",
            "screen.unlock",
            "screen.phone_act",
            "host.terminal_open",
            "host.file_write",
            "host.credential_clean",
            "phone.run",
            "phone.start",
            "phone.stop",
            "host.clean_apply",
            "host.ops_apply",
            "host.restore_undo",
        ] {
            assert!(is_fenced_method(m), "{m}");
        }
        for m in [
            "agent.list",
            "agent.read",
            "host.status",
            "phone.status",
            "screen.look",
            "screen.phone_look",
            "screen.ui",
            "screen.app_look",
            "screen.app_ui",
            "screen.phone_ui",
            "screen.status",
            "screen.clipboard",
            "agent.kill",
            "host.clean_look",
            "host.restore_begin",
            "host.restore_seal",
            "host.restore_list",
        ] {
            assert!(!is_fenced_method(m), "{m}");
        }
    }
}
