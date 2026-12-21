//! The voter: the side of the lease that says yes or no. A voter promises one term at a time and
//! never goes back on a promise, so it keeps the promise on disk before it answers.

use crate::proto::{Reply, Request, Term};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

/// How long a granted lease lasts, by the voter's own clock.
pub const LEASE_MS: u64 = 90_000;

/// What a voter remembers: the newest term it promised and who holds it. Times are the voter's own
/// wall clock in milliseconds, so they survive a restart; no clock but its own is ever compared.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoterState {
    pub term: Term,
    pub holder: Option<String>,
    pub granted_at_ms: u64,
    pub expires_at_ms: u64,
}

impl VoterState {
    /// What is left of the lease at `now_ms`. Never more than a whole lease, so a clock that was
    /// set back cannot hold a dead leader's seat for hours.
    fn left_ms(&self, now_ms: u64) -> u64 {
        self.expires_at_ms.saturating_sub(now_ms).min(LEASE_MS)
    }
}

/// The voting rules, with no clock and no disk: the caller passes the time and keeps what changed.
#[derive(Debug, Clone, Default)]
pub struct Voter {
    state: VoterState,
}

impl Voter {
    pub fn new(state: VoterState) -> Self {
        Self { state }
    }

    pub fn state(&self) -> &VoterState {
        &self.state
    }

    /// Answers one request. The second value is whether the state changed and must be kept
    /// before the reply is sent.
    pub fn handle(&mut self, req: &Request, now_ms: u64) -> (Reply, bool) {
        if req.validate().is_err() {
            return (self.denied(now_ms), false);
        }
        match req {
            Request::Peek => (
                Reply::State {
                    term: self.state.term,
                    holder: self.state.holder.clone(),
                    held_ms: self.state.left_ms(now_ms),
                },
                false,
            ),
            Request::Acquire { term, node } => {
                let s = &self.state;
                let held_by_other = s.left_ms(now_ms) > 0 && s.holder.as_deref() != Some(node);
                if *term <= s.term || held_by_other {
                    return (self.denied(now_ms), false);
                }
                self.grant(*term, node, now_ms)
            }
            Request::Renew { term, node } => {
                // Even a lease that has run out is renewed by its holder: nobody was promised a
                // newer term here, so nothing was given to anyone else.
                if *term == self.state.term && self.state.holder.as_deref() == Some(node) {
                    self.grant(*term, node, now_ms)
                } else {
                    (self.denied(now_ms), false)
                }
            }
            Request::Release { term, node } => {
                if *term == self.state.term && self.state.holder.as_deref() == Some(node) {
                    self.state.expires_at_ms = now_ms;
                    (Reply::Released, true)
                } else {
                    (self.denied(now_ms), false)
                }
            }
        }
    }

    fn grant(&mut self, term: Term, node: &str, now_ms: u64) -> (Reply, bool) {
        self.state = VoterState {
            term,
            holder: Some(node.to_owned()),
            granted_at_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(LEASE_MS),
        };
        (
            Reply::Granted {
                term,
                lease_ms: LEASE_MS,
            },
            true,
        )
    }

    fn denied(&self, now_ms: u64) -> Reply {
        Reply::Denied {
            term: self.state.term,
            holder: self.state.holder.clone(),
            held_ms: self.state.left_ms(now_ms),
        }
    }
}

/// Where a voter keeps its promise.
pub trait VoterStore: Send + Sync {
    fn load(&self) -> std::io::Result<VoterState>;
    fn save(&self, state: &VoterState) -> std::io::Result<()>;
}

/// A [`Voter`] with its store and a clock, safe to share between the tasks that answer streams.
pub struct SharedVoter {
    voter: Mutex<Voter>,
    store: Box<dyn VoterStore>,
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
}

impl SharedVoter {
    /// Opens the voter with whatever the store holds (nothing yet is a voter that promised nothing).
    pub fn open(
        store: impl VoterStore + 'static,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let state = store.load()?;
        Ok(Self {
            voter: Mutex::new(Voter::new(state)),
            store: Box::new(store),
            clock: Box::new(clock),
        })
    }

    /// A voter on the system clock.
    pub fn open_on_wall_clock(store: impl VoterStore + 'static) -> std::io::Result<Self> {
        Self::open(store, wall_ms)
    }

    /// Answers a request. A vote is given only after it is kept: when the store fails, the answer
    /// is no, because a vote that a restart could forget is a vote two leaders could share.
    pub fn handle(&self, req: &Request) -> Reply {
        let mut guard = self.voter.lock().unwrap_or_else(|e| e.into_inner());
        let now = (self.clock)();
        let mut next = guard.clone();
        let (reply, changed) = next.handle(req, now);
        if changed && let Err(e) = self.store.save(next.state()) {
            tracing::error!("the hub lease could not be saved, voting no: {e}");
            return guard.denied(now);
        }
        *guard = next;
        reply
    }

    pub fn state(&self) -> VoterState {
        self.voter
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .state
            .clone()
    }

    /// The holder of a lease that is still live, with its term: who the edge should route to.
    pub fn live_holder(&self) -> Option<(Term, String)> {
        let state = self.state();
        let holder = state.holder.clone()?;
        (state.left_ms((self.clock)()) > 0).then_some((state.term, holder))
    }
}

pub fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acquire(term: Term, node: &str) -> Request {
        Request::Acquire {
            term,
            node: node.into(),
        }
    }

    fn renew(term: Term, node: &str) -> Request {
        Request::Renew {
            term,
            node: node.into(),
        }
    }

    #[test]
    fn a_fresh_voter_grants_the_first_term() {
        let mut v = Voter::default();
        let (reply, changed) = v.handle(&acquire(1, "mac"), 1_000);
        assert_eq!(
            reply,
            Reply::Granted {
                term: 1,
                lease_ms: LEASE_MS
            }
        );
        assert!(changed);
        assert_eq!(v.state().holder.as_deref(), Some("mac"));
    }

    #[test]
    fn a_live_lease_is_not_taken_by_another_node() {
        let mut v = Voter::default();
        v.handle(&acquire(1, "mac"), 0);
        let (reply, changed) = v.handle(&acquire(2, "note"), LEASE_MS - 1);
        assert!(!changed);
        assert_eq!(
            reply,
            Reply::Denied {
                term: 1,
                holder: Some("mac".into()),
                held_ms: 1
            }
        );
        // The same request a millisecond later succeeds: the lease ran out.
        let (reply, _) = v.handle(&acquire(2, "note"), LEASE_MS);
        assert_eq!(
            reply,
            Reply::Granted {
                term: 2,
                lease_ms: LEASE_MS
            }
        );
    }

    #[test]
    fn an_old_term_is_never_granted_again() {
        let mut v = Voter::default();
        v.handle(&acquire(5, "mac"), 0);
        let (reply, _) = v.handle(&acquire(5, "mac"), LEASE_MS * 2);
        assert!(matches!(reply, Reply::Denied { term: 5, .. }));
        let (reply, _) = v.handle(&acquire(4, "note"), LEASE_MS * 2);
        assert!(matches!(reply, Reply::Denied { term: 5, .. }));
    }

    #[test]
    fn only_the_holder_renews_and_a_renewal_starts_a_whole_lease() {
        let mut v = Voter::default();
        v.handle(&acquire(1, "mac"), 0);
        let (reply, _) = v.handle(&renew(1, "note"), 10_000);
        assert!(matches!(reply, Reply::Denied { .. }));
        let (reply, changed) = v.handle(&renew(1, "mac"), 20_000);
        assert!(changed);
        assert_eq!(
            reply,
            Reply::Granted {
                term: 1,
                lease_ms: LEASE_MS
            }
        );
        assert_eq!(v.state().expires_at_ms, 20_000 + LEASE_MS);
    }

    #[test]
    fn a_holder_whose_lease_ran_out_can_renew_until_someone_else_is_promised_a_term() {
        let mut v = Voter::default();
        v.handle(&acquire(1, "mac"), 0);
        let (reply, _) = v.handle(&renew(1, "mac"), LEASE_MS * 3);
        assert!(matches!(reply, Reply::Granted { .. }));
        v.handle(&acquire(2, "note"), LEASE_MS * 10);
        let (reply, _) = v.handle(&renew(1, "mac"), LEASE_MS * 10 + 1);
        assert!(matches!(reply, Reply::Denied { term: 2, .. }));
    }

    #[test]
    fn a_release_frees_the_seat_at_once_but_keeps_the_term() {
        let mut v = Voter::default();
        v.handle(&acquire(1, "mac"), 0);
        let (reply, changed) = v.handle(
            &Request::Release {
                term: 1,
                node: "mac".into(),
            },
            5_000,
        );
        assert_eq!((reply, changed), (Reply::Released, true));
        let (reply, _) = v.handle(&acquire(1, "note"), 5_001);
        assert!(
            matches!(
                reply,
                Reply::Denied {
                    term: 1,
                    held_ms: 0,
                    ..
                }
            ),
            "term 1 is spent"
        );
        let (reply, _) = v.handle(&acquire(2, "note"), 5_001);
        assert!(matches!(reply, Reply::Granted { term: 2, .. }));
    }

    #[test]
    fn a_clock_set_back_cannot_pin_a_dead_leader_in_place() {
        let mut v = Voter::default();
        v.handle(&acquire(1, "mac"), 10_000_000);
        // The wall clock jumped back by an hour: the lease still counts as at most one lease.
        let now = 10_000_000 - 3_600_000;
        let (reply, _) = v.handle(&Request::Peek, now);
        assert!(matches!(
            reply,
            Reply::State {
                held_ms: LEASE_MS,
                ..
            }
        ));
    }

    #[test]
    fn a_bad_request_changes_nothing() {
        let mut v = Voter::default();
        let (reply, changed) = v.handle(&acquire(0, "mac"), 0);
        assert!(matches!(reply, Reply::Denied { term: 0, .. }));
        assert!(!changed);
    }

    #[test]
    fn a_vote_that_cannot_be_kept_is_not_given() {
        struct Broken;
        impl VoterStore for Broken {
            fn load(&self) -> std::io::Result<VoterState> {
                Ok(VoterState::default())
            }
            fn save(&self, _: &VoterState) -> std::io::Result<()> {
                Err(std::io::Error::other("disk full"))
            }
        }
        let voter = SharedVoter::open(Broken, || 0).unwrap();
        assert!(matches!(
            voter.handle(&acquire(1, "mac")),
            Reply::Denied { term: 0, .. }
        ));
        assert_eq!(voter.state(), VoterState::default());
    }
}
