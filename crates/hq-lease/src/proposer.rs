//! The proposer: the side that wants the seat. It decides when to ask the voters, counts their
//! answers, and steps down on its own before its lease can run out at the voters. No clock and no
//! network: the caller passes a monotonic time in milliseconds and the replies it got.

use crate::proto::{Reply, Request, Term};
use crate::voter::LEASE_MS;

/// How often a leader renews.
pub const RENEW_EVERY_MS: u64 = 20_000;
/// A leader that has not had a quorum in this long steps down. It is shorter than [`LEASE_MS`] by
/// 30 s, so the old leader has stopped before any voter can give the seat to another node.
pub const STEP_DOWN_MS: u64 = 60_000;
/// Each place in the failover order waits this much longer than the one before it, so the
/// MacBook Pro tries before the Note 10+ when both see the seat empty.
pub const STAGGER_MS: u64 = 10_000;

const _: () = assert!(STEP_DOWN_MS < LEASE_MS);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Standby,
    Leader { term: Term },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The seat is ours at `term`.
    Acquired {
        term: Term,
    },
    Renewed,
    /// A voter has promised a newer term to someone else: stepped down at once.
    Lost {
        newer: Term,
    },
    /// Not enough votes. The indexes are the voters that did vote yes, to hand their votes back.
    Failed {
        granted: Vec<usize>,
    },
    /// A renewal did not reach a quorum. Still the leader, until [`Proposer::tick`] says otherwise.
    Missed,
    /// Nothing was asked.
    Idle,
}

pub struct Proposer {
    me: String,
    voters: usize,
    /// Place in the failover order (0 first), or `None` for a node that only takes over when told
    /// to (the phone that travels).
    rank: Option<u32>,
    role: Role,
    highest_seen: Term,
    /// When the last round that reached a quorum was sent: the lease is good until this plus
    /// [`STEP_DOWN_MS`].
    last_quorum_sent: Option<u64>,
    next_at: u64,
    wanted: bool,
    /// Votes needed in place of a majority, after the owner's tap (see [`Proposer::take_over`]).
    quorum_override: Option<usize>,
}

impl Proposer {
    pub fn new(me: impl Into<String>, voters: usize, rank: Option<u32>) -> Self {
        Self {
            me: me.into(),
            voters,
            rank,
            role: Role::Standby,
            highest_seen: 0,
            last_quorum_sent: None,
            next_at: u64::from(rank.unwrap_or(0)) * STAGGER_MS,
            wanted: false,
            quorum_override: None,
        }
    }

    pub fn role(&self) -> Role {
        self.role
    }

    pub fn highest_seen(&self) -> Term {
        self.highest_seen
    }

    /// Votes that make a quorum: a majority of the voters.
    pub fn quorum(&self) -> usize {
        self.quorum_override.unwrap_or(self.voters / 2 + 1)
    }

    /// Whether this node may act as the leader right now: it holds the seat and the last quorum is
    /// recent enough that no voter can have given it away.
    pub fn leads(&self, now: u64) -> bool {
        match (self.role, self.last_quorum_sent) {
            (Role::Leader { .. }, Some(at)) => now.saturating_sub(at) < STEP_DOWN_MS,
            _ => false,
        }
    }

    /// The owner tapped "take over on this phone": ask now, and accept one yes in place of a
    /// majority for as long as this node leads. The voters still refuse a seat whose lease is live,
    /// so the tap cannot pull the seat from a leader that is still reaching them; it works when
    /// the leader and the other voters cannot be reached, which is when the owner taps.
    pub fn take_over(&mut self) {
        self.claim();
        self.quorum_override = Some(1);
    }

    /// Ask for the seat now, on a majority, and keep asking every [`RENEW_EVERY_MS`] until it is
    /// ours (a planned switch to this node, once the old leader has given the seat up).
    pub fn claim(&mut self) {
        self.wanted = true;
        self.next_at = 0;
    }

    /// The next request to send at `now`, if one is due. The caller sends it to every voter and
    /// passes the replies to [`Proposer::step`].
    pub fn due(&mut self, now: u64) -> Option<Request> {
        match self.role {
            Role::Leader { term } if now >= self.next_at => {
                self.next_at = now + RENEW_EVERY_MS;
                Some(Request::Renew {
                    term,
                    node: self.me.clone(),
                })
            }
            Role::Standby if (self.wanted || self.rank.is_some()) && now >= self.next_at => {
                let wait = RENEW_EVERY_MS + u64::from(self.rank.unwrap_or(0)) * STAGGER_MS;
                self.next_at = now + wait;
                Some(Request::Acquire {
                    term: self.highest_seen + 1,
                    node: self.me.clone(),
                })
            }
            _ => None,
        }
    }

    /// Counts the replies to `req`, sent at `sent_at`. `replies` has one entry per voter, `None`
    /// for one that did not answer.
    pub fn step(&mut self, req: &Request, sent_at: u64, replies: &[Option<Reply>]) -> Outcome {
        for reply in replies.iter().flatten() {
            if let Reply::Denied { term, .. } | Reply::State { term, .. } = reply {
                self.highest_seen = self.highest_seen.max(*term);
            }
        }
        let (term, acquiring) = match req {
            Request::Acquire { term, .. } => (*term, true),
            Request::Renew { term, .. } => (*term, false),
            _ => return Outcome::Idle,
        };
        let granted: Vec<usize> = replies
            .iter()
            .enumerate()
            .filter(|(_, r)| matches!(r, Some(Reply::Granted { term: t, .. }) if *t == term))
            .map(|(i, _)| i)
            .collect();
        if granted.len() >= self.quorum() {
            self.highest_seen = self.highest_seen.max(term);
            self.last_quorum_sent = Some(sent_at);
            self.role = Role::Leader { term };
            self.wanted = false;
            return if acquiring {
                self.next_at = sent_at + RENEW_EVERY_MS;
                Outcome::Acquired { term }
            } else {
                Outcome::Renewed
            };
        }
        if acquiring {
            // A short count is not a seat. A wanted take-over that fell short waits for the next
            // try; the owner's one yes is kept until it succeeds or the node is told otherwise.
            return Outcome::Failed { granted };
        }
        if self.highest_seen > term {
            self.stand_down();
            return Outcome::Lost {
                newer: self.highest_seen,
            };
        }
        Outcome::Missed
    }

    /// Checks the clock. A leader that has gone [`STEP_DOWN_MS`] without a quorum steps down; the
    /// return value says so once.
    pub fn tick(&mut self, now: u64) -> bool {
        if matches!(self.role, Role::Leader { .. }) && !self.leads(now) {
            self.stand_down();
            return true;
        }
        false
    }

    /// Gives the seat up on purpose (a planned switch): the request to send to every voter. This
    /// node does not ask for the seat back for two renewal periods, which is the time the node it
    /// handed the seat to has to claim it (the seat is empty until it does).
    pub fn release(&mut self, now: u64) -> Option<Request> {
        let Role::Leader { term } = self.role else {
            return None;
        };
        self.stand_down();
        self.next_at = now + 2 * RENEW_EVERY_MS;
        Some(Request::Release {
            term,
            node: self.me.clone(),
        })
    }

    fn stand_down(&mut self) {
        self.role = Role::Standby;
        self.last_quorum_sent = None;
        self.quorum_override = None;
        self.wanted = false;
    }
}
