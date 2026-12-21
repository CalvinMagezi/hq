//! Which of the owner's devices leads HQ, and how everything else knows.
//!
//! One node is the leader at a time (the MacBook Pro by default, the Note 10+ if it is down, the
//! travelling phone when the owner says so). Leadership is a **term** that only goes up, held under
//! a 90 second **lease** that three **voters** (the MacBook Pro, the Note 10+ and the edge) grant,
//! two of three. Every order a leader gives a host carries its term, and a host (or the edge)
//! refuses an order from a lower term than it has seen, so a stale leader cannot start or steer
//! anything. The pieces:
//!
//! - [`Voter`] and [`SharedVoter`]: the yes or no, kept on disk before it is said.
//! - [`Proposer`]: when to ask, how to count, when to step down. No clock, no network.
//! - [`driver`]: the loop that runs a proposer against its voters over any transport.
//! - [`wire`]: one JSON line each way on any async stream, the protocol `hq/hub-lease/1`.
//! - [`failover`]: when a standby phone takes HQ, or the hub hands it over first.
//! - [`TermFence`]: what a host does with the term an order carries.
//! - [`Stance`]: what this process is, for the code that sends orders.
//!
//! Design and the cases it was drawn for: the walk-away brief, section 9.2.

pub mod driver;
pub mod failover;
mod fence;
pub mod home;
mod proposer;
mod proto;
mod store;
mod voter;
pub mod wire;

pub use fence::{Stale, TermFence, is_fenced_method};
pub use proposer::{Outcome, Proposer, RENEW_EVERY_MS, Role, STAGGER_MS, STEP_DOWN_MS};
pub use proto::{MAX_LINE, MAX_NODE_LEN, ProtoError, Reply, Request, Term};
pub use store::FileStore;
pub use voter::{LEASE_MS, SharedVoter, Voter, VoterState, VoterStore, wall_ms};

use std::sync::atomic::{AtomicU64, Ordering};

/// The protocol the voters speak. One bidirectional stream carries one request line and one reply
/// line (see [`wire`]).
pub const LEASE_ALPN: &[u8] = b"hq/hub-lease/1";

/// What this process is in the hub's eyes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stance {
    /// No lease is configured: a single hub, as it always was. Orders carry no term.
    Unclustered,
    /// Part of a cluster and not the leader: must not give orders that start or steer work.
    Standby,
    /// The leader at this term: orders carry it.
    Leading(Term),
}

const STANDBY: u64 = u64::MAX;
static STANCE: AtomicU64 = AtomicU64::new(0);

pub fn set_stance(stance: Stance) {
    let raw = match stance {
        Stance::Unclustered => 0,
        Stance::Standby => STANDBY,
        Stance::Leading(term) => term.min(STANDBY - 1),
    };
    STANCE.store(raw, Ordering::SeqCst);
}

pub fn stance() -> Stance {
    match STANCE.load(Ordering::SeqCst) {
        0 => Stance::Unclustered,
        STANDBY => Stance::Standby,
        term => Stance::Leading(term),
    }
}

/// The key a leader puts in the params of a fenced order, and a host strips before it reads them.
pub const TERM_PARAM: &str = "_hq_term";

#[cfg(test)]
mod tests;
