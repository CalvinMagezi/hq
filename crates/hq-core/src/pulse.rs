//! The pulse: when HQ speaks first after its helpers went quiet.
//!
//! Design: vault note `Proactive-Daemon-Heartbeat-Approvals-Ask-Design-2026-12-19`, section 3.
//! This module is the pure half, like [`crate::briefs`]: plain facts in, one decision out. No
//! database, no clock, no model, no network, so every rule is a table test with a time machine.
//!
//! The rules in one breath. Ask the database, never the model, whether anything needs saying. The
//! model runs only when the owner is away, nothing is live, open work remains and the state has
//! changed since the last time it ran (one "wrap" turn). If that turn ends asking the owner
//! something, the ask is repeated at most twice more (0, +30 min, +2 h), never in sleep hours,
//! then HQ goes quiet until any sign of the owner and then shows one return card.

use serde::{Deserialize, Serialize};

pub mod moments;

/// Source of the return card shown after a dormant stretch. Device only (`types::DEVICE_ONLY_SOURCES`)
/// and outside the shared nudge budget like the briefs: one card per away episode.
pub const RETURN_SOURCE: &str = "pulse_return";

/// The owner counts as away after this long with no sign.
pub const AWAY_SECS: i64 = 20 * 60;
/// Asks per away episode: the turn's own, then two repeats.
pub const MAX_TRIES: u32 = 3;
/// Try 2 comes this long after try 1.
pub const SECOND_TRY_SECS: i64 = 30 * 60;
/// Try 3 comes this long after try 2 was due.
pub const THIRD_TRY_SECS: i64 = 2 * 60 * 60;
/// Two tries are never closer than this, even when sleep hours pushed both to the same moment.
pub const MIN_TRY_GAP_SECS: i64 = 30 * 60;
/// Wrap turns in one away episode. A wrap that ended with nothing to say may run again when the
/// state changes, up to this many; one that asked the owner something ends the episode's wraps.
pub const MAX_WRAPS: u32 = 3;
/// A wrap turn that never reported back (a restart ate it) is given up on after this long.
pub const WAKE_LOST_SECS: i64 = 15 * 60;
/// Tasks touched within this long count as live work; older ones are the park batch's.
pub const FRESH_SECS: i64 = 48 * 60 * 60;
/// An episode whose `ask_ref` starts with this follows `ask_owner` cards, not a wrap turn's reply.
pub const ASK_REF_PREFIX: &str = "ask:";
/// After the third try went out, an ask with a reversible default waits this long before HQ takes it.
pub const DEFAULT_GRACE_SECS: i64 = 30 * 60;

/// Where an away episode stands. "Active" and "idle with work" are read from the facts, not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Nothing is asked of the owner.
    Idle,
    /// A wrap turn was started and has not ended.
    Waking,
    /// HQ asked something and is repeating it on the ladder.
    NeedsOwner,
    /// Three tries went unseen: no pushes, no model turns, until the owner shows up.
    Dormant,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Idle => "idle",
            State::Waking => "waking",
            State::NeedsOwner => "needs_owner",
            State::Dormant => "dormant",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "waking" => State::Waking,
            "needs_owner" => State::NeedsOwner,
            "dormant" => State::Dormant,
            _ => State::Idle,
        }
    }
}

/// What is stored per thread between passes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Episode {
    pub state: State,
    /// The state hash the last wrap ran for. An unchanged state never wakes the model twice.
    pub hash: String,
    /// The progress hash when work last moved (kept for continue turns inside a charter).
    pub progress_hash: String,
    /// The owner's last sign when this episode began; a later sign ends it.
    pub owner_seen_at: i64,
    pub wraps: u32,
    pub tries: u32,
    pub next_try_at: i64,
    /// When the next try was due before sleep hours moved it; the ladder counts from here.
    pub try_due: i64,
    pub waking_since: i64,
    pub dormant_since: i64,
    /// Where the ask lives (the chat message the wrap turn wrote, or an ask id).
    pub ask_ref: Option<String>,
    /// An ask that may buzz once in sleep hours (money, security, data loss, urgency now).
    pub urgent: bool,
    /// Wake no earlier than this (a lane's quota window resets then). 0 means no wait.
    pub next_wake_at: i64,
    /// What was last recorded as the reason for silence, so the ledger has one row per change.
    pub silent_rule: String,
}

impl Episode {
    pub fn fresh(owner_seen_at: i64, hash: &str) -> Self {
        Self {
            state: State::Idle,
            hash: hash.to_string(),
            progress_hash: String::new(),
            owner_seen_at,
            wraps: 0,
            tries: 0,
            next_try_at: 0,
            try_due: 0,
            waking_since: 0,
            dormant_since: 0,
            ask_ref: None,
            urgent: false,
            next_wake_at: 0,
            silent_rule: String::new(),
        }
    }
}

/// The owner's sleep hours, in their own clock: minutes after local midnight and the zone's
/// offset from UTC now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sleep {
    pub start_min: u32,
    pub end_min: u32,
    pub offset_secs: i64,
}

impl Sleep {
    /// `21:00-07:00` in a zone `offset_secs` ahead of UTC. Empty or malformed means no sleep hours.
    pub fn parse(spec: &str, offset_secs: i64) -> Option<Self> {
        let (a, b) = spec.trim().split_once('-')?;
        let minutes = |s: &str| {
            let (h, m) = s.trim().split_once(':')?;
            let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
            (h < 24 && m < 60).then_some(h * 60 + m)
        };
        let (start_min, end_min) = (minutes(a)?, minutes(b)?);
        (start_min != end_min).then_some(Self {
            start_min,
            end_min,
            offset_secs,
        })
    }

    fn local_minute(&self, ts: i64) -> u32 {
        ((ts + self.offset_secs).rem_euclid(86_400) / 60) as u32
    }

    pub fn contains(&self, ts: i64) -> bool {
        let m = self.local_minute(ts);
        if self.start_min > self.end_min {
            m >= self.start_min || m < self.end_min
        } else {
            m >= self.start_min && m < self.end_min
        }
    }

    /// `ts` itself, or the moment the sleep window it falls in ends.
    pub fn hold(&self, ts: i64) -> i64 {
        if !self.contains(ts) {
            return ts;
        }
        let m = self.local_minute(ts);
        let ahead = (i64::from(self.end_min) - i64::from(m)).rem_euclid(1440);
        let into_minute = (ts + self.offset_secs).rem_euclid(60);
        ts + ahead * 60 - into_minute
    }
}

/// Things that keep the pulse quiet because HQ or a helper is already on it. Only this chat's own
/// work counts: a helper that is working, not one left open and idle, and never an outside agent's
/// claim on a task.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Live {
    pub chat_turn: bool,
    pub helpers: u32,
    pub subagents: u32,
    pub queued: u32,
}

impl Live {
    pub fn any(&self) -> bool {
        self.chat_turn || self.helpers + self.subagents + self.queued > 0
    }

    /// What is live, in fixed words and counts, so the ledger can say what kept HQ quiet.
    pub fn describe(&self) -> String {
        let chat = self.chat_turn.then(|| "a reply being written".to_string());
        let counted = [
            (self.helpers, "working helpers"),
            (self.subagents, "background tasks"),
            (self.queued, "waiting to start"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("{n} {what}"));
        chat.into_iter()
            .chain(counted)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Work left over that someone has to decide on or carry on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Open {
    pub review: u32,
    pub blocked: u32,
    /// In progress, touched lately, held by nobody.
    pub idle_in_progress: u32,
    /// Helpers that ended since the owner was last seen.
    pub finished_unseen: u32,
}

impl Open {
    pub fn any(&self) -> bool {
        self.review + self.blocked + self.idle_in_progress + self.finished_unseen > 0
    }
}

/// The `ask_owner` cards that wait for an answer (not snoozed, not lapsed, not answered).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Asks {
    pub waiting: u32,
    /// When the oldest of them was put to the owner.
    pub oldest: i64,
    /// How many of them carry a reversible `default_after`.
    pub defaults: u32,
    /// When the newest of those was put to the owner.
    pub newest_default: i64,
}

/// Whether today's one summary message is still to be said ([`moments`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Daily {
    #[default]
    No,
    /// It comes within hours, this morning: what finished overnight goes in it.
    Soon,
    /// Due, written by one short turn.
    Due,
    /// That turn left nothing in the chat: say the counts in fixed words.
    Plain,
}

impl Daily {
    /// Whether it is to be said now.
    pub fn is_due(self) -> bool {
        matches!(self, Daily::Due | Daily::Plain)
    }
}

/// Everything one pass reads, as plain values.
#[derive(Debug, Clone)]
pub struct Facts {
    pub now: i64,
    /// The owner's newest sign on any device, if there has ever been one.
    pub owner_last_seen: Option<i64>,
    /// A screen shows the chat right now.
    pub looking: bool,
    pub sleep: Option<Sleep>,
    pub live: Live,
    pub open: Open,
    pub asks: Asks,
    pub hash: String,
    pub progress_hash: String,
    /// The earliest moment a lane the wrap turn could run on is usable again, when none is now.
    pub lane_free_at: Option<i64>,
    /// The chat's charter, when one that covers the driver's limits is in force.
    pub charter: Option<CharterFacts>,
    pub daily: Daily,
    /// The owner walked away on purpose (`crate::walk_away`): nothing reaches them until it ends.
    pub walk_away: bool,
}

/// What the planner needs of a charter (`docs/security/CHARTERS.md`): the owner already said yes to
/// the work, so a quiet chat is carried on, not just wrapped up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CharterFacts {
    /// Turns in a row that may leave the work unchanged before the pulse stops (the charter's own
    /// no-progress rule).
    pub no_progress_turns: u32,
    /// When work that waited for a lane may start again (its quota window resets then). 0: no wait.
    pub wake_at: i64,
}

/// Why nothing was done. Written to the ledger once per change, so "why was HQ quiet" has an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    OwnerHere,
    LiveWork,
    NoOpenWork,
    SameState,
    WrapCap,
    Waking,
    LadderWaiting,
    Sleeping,
    Dormant,
    WaitingForLane,
    /// Work is left over but none of it just finished: the morning's summary has it.
    LeftForSummary,
    WalkAway,
}

impl Why {
    pub fn as_str(self) -> &'static str {
        match self {
            Why::OwnerHere => "owner_here",
            Why::LiveWork => "live_work",
            Why::NoOpenWork => "no_open_work",
            Why::SameState => "same_state",
            Why::WrapCap => "wrap_cap",
            Why::Waking => "waking",
            Why::LadderWaiting => "ladder_waiting",
            Why::Sleeping => "sleeping",
            Why::Dormant => "dormant",
            Why::WaitingForLane => "waiting_for_lane",
            Why::LeftForSummary => "left_for_summary",
            Why::WalkAway => "walk_away",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Nothing(Why),
    /// Start one wrap turn: summarise what finished, propose the next step or say nothing.
    Wrap,
    /// A charter is in force: start one turn that carries the work on (start the next freed task,
    /// open the pull request, move to a free lane) and says what it did, or nothing.
    Continue,
    /// Repeat the ask (`try_n` is 2 or 3), at the same words.
    Outreach {
        try_n: u32,
        buzz_in_sleep: bool,
    },
    /// The owner is back after a dormant stretch: show one card built from the ledgers.
    Return,
    /// `ask_owner` cards are waiting and the owner is away: start the ladder (the cards' own push
    /// was try 1).
    Track,
    /// Three tries went unseen and the grace passed: answer every waiting ask that has a
    /// reversible default with it, and say so on the return card.
    TakeDefaults,
    /// Say today's one summary: in one short turn, or in fixed words when no lane has room.
    Daily {
        plain: bool,
    },
}

#[derive(Debug, Clone)]
pub struct Step {
    pub action: Action,
    pub next: Episode,
}

/// The one decision of a pass.
pub fn plan(ep: &Episode, f: &Facts) -> Step {
    let mut next = ep.clone();
    let seen = f.owner_last_seen.unwrap_or(0);
    // Any new sign of the owner ends the episode: the ladder stops, the counts start over, and a
    // dormant stretch gets its return card. The hash stays, so an unchanged state stays quiet.
    if seen > ep.owner_seen_at {
        let was_dormant = ep.state == State::Dormant;
        next = Episode::fresh(seen, &ep.hash);
        return Step {
            action: if was_dormant {
                Action::Return
            } else {
                Action::Nothing(Why::OwnerHere)
            },
            next,
        };
    }
    let away = !f.looking && f.owner_last_seen.is_none_or(|at| f.now - at >= AWAY_SECS);
    if !away {
        return nothing(next, Why::OwnerHere);
    }
    match ep.state {
        State::Dormant => {
            let due = ep.next_wake_at > 0 && f.now >= ep.next_wake_at;
            if due {
                next.next_wake_at = 0;
            }
            if due && f.asks.defaults > 0 {
                return Step {
                    action: Action::TakeDefaults,
                    next,
                };
            }
            nothing(next, Why::Dormant)
        }
        State::Waking => {
            if f.now - ep.waking_since >= WAKE_LOST_SECS {
                next.state = State::Idle;
                nothing(next, Why::NoOpenWork)
            } else {
                nothing(next, Why::Waking)
            }
        }
        State::NeedsOwner => ladder(ep, f, next),
        State::Idle => {
            // A question on a card outranks everything else: no wrap, no waiting for helpers.
            if f.asks.waiting > 0 {
                let began = f.asks.oldest.max(ep.owner_seen_at);
                let first = f.sleep.map_or(began, |s| s.hold(began));
                next.state = State::NeedsOwner;
                next.ask_ref = Some(format!("{ASK_REF_PREFIX}cards"));
                next.urgent = false;
                next.tries = 1;
                next.try_due = first + SECOND_TRY_SECS;
                next.next_try_at = f.sleep.map_or(next.try_due, |s| s.hold(next.try_due));
                return Step {
                    action: Action::Track,
                    next,
                };
            }
            if f.live.any() {
                return nothing(next, Why::LiveWork);
            }
            if let Some(charter) = f.charter {
                return carry_on(ep, f, charter, next);
            }
            if !f.open.any() {
                return nothing(next, Why::NoOpenWork);
            }
            if f.hash == ep.hash {
                return nothing(next, Why::SameState);
            }
            if ep.wraps >= MAX_WRAPS {
                return nothing(next, Why::WrapCap);
            }
            if let Some(at) = f.lane_free_at.filter(|at| *at > f.now) {
                next.next_wake_at = at;
                return nothing(next, Why::WaitingForLane);
            }
            Step {
                action: Action::Wrap,
                next: start_turn(next, f),
            }
        }
    }
}

/// Marks the episode as running a turn that began now, for the state it saw.
fn start_turn(mut next: Episode, f: &Facts) -> Episode {
    next.next_wake_at = 0;
    next.state = State::Waking;
    next.waking_since = f.now;
    next.hash = f.hash.clone();
    next.progress_hash = f.progress_hash.clone();
    next.wraps += 1;
    next
}

/// The owner is away, nothing is live and a charter is in force: carry the work on instead of only
/// summarising it. The same quiet rules hold (an unchanged state never wakes the model twice), plus
/// two charter ones: a timed wait that has ended starts a turn even with nothing else changed, and
/// the cap is the charter's no-progress rule, counted in turns that left the work as it was
/// (`progress_hash` moved: the count starts over).
fn carry_on(ep: &Episode, f: &Facts, charter: CharterFacts, mut next: Episode) -> Step {
    let waiting = charter.wake_at > f.now;
    if waiting {
        next.next_wake_at = charter.wake_at;
        return nothing(next, Why::WaitingForLane);
    }
    let wait_over = charter.wake_at > 0;
    if !wait_over {
        if !f.open.any() {
            return nothing(next, Why::NoOpenWork);
        }
        if f.hash == ep.hash {
            return nothing(next, Why::SameState);
        }
    }
    if f.progress_hash != ep.progress_hash {
        next.wraps = 0;
    }
    if next.wraps >= charter.no_progress_turns.max(1) {
        return nothing(next, Why::WrapCap);
    }
    if let Some(at) = f.lane_free_at.filter(|at| *at > f.now) {
        next.next_wake_at = at;
        return nothing(next, Why::WaitingForLane);
    }
    Step {
        action: Action::Continue,
        next: start_turn(next, f),
    }
}

fn nothing(next: Episode, why: Why) -> Step {
    Step {
        action: Action::Nothing(why),
        next,
    }
}

fn ladder(ep: &Episode, f: &Facts, mut next: Episode) -> Step {
    let on_cards = ep
        .ask_ref
        .as_deref()
        .is_some_and(|r| r.starts_with(ASK_REF_PREFIX));
    if on_cards {
        // The cards were answered, dismissed, snoozed or lapsed: nothing to repeat.
        if f.asks.waiting == 0 {
            next.state = State::Idle;
            next.ask_ref = None;
            next.tries = 0;
            return nothing(next, Why::NoOpenWork);
        }
    } else if f.live.any() {
        return nothing(next, Why::LiveWork);
    }
    if f.now < ep.next_try_at {
        return nothing(next, Why::LadderWaiting);
    }
    let asleep = f.sleep.is_some_and(|s| s.contains(f.now));
    let buzz = ep.urgent && ep.tries <= 1;
    if asleep && !buzz {
        return nothing(next, Why::Sleeping);
    }
    let try_n = ep.tries + 1;
    next.tries = try_n;
    if try_n >= MAX_TRIES {
        next.state = State::Dormant;
        next.dormant_since = f.now;
        next.next_wake_at = if on_cards && f.asks.defaults > 0 {
            f.now + DEFAULT_GRACE_SECS
        } else {
            0
        };
    } else {
        (next.try_due, next.next_try_at) = next_try(ep.try_due, f.now, f.sleep);
    }
    Step {
        action: Action::Outreach {
            try_n,
            buzz_in_sleep: asleep && buzz,
        },
        next,
    }
}

/// The third try: due 2 hours after the second was due, pushed out of sleep hours, and never
/// closer than [`MIN_TRY_GAP_SECS`] to the try just made. Returns (due, held).
fn next_try(second_due: i64, now: i64, sleep: Option<Sleep>) -> (i64, i64) {
    let due = second_due + THIRD_TRY_SECS;
    let held = sleep.map_or(due, |s| s.hold(due));
    (due, held.max(now + MIN_TRY_GAP_SECS))
}

/// After a wrap turn ended: the owner was asked something (`ask_ref`), or nothing was said. The
/// turn's own notice was try 1; try 2 follows 30 minutes later, never inside sleep hours.
pub fn after_wrap(
    ep: &Episode,
    now: i64,
    asked: Option<String>,
    urgent: bool,
    sleep: Option<Sleep>,
) -> Episode {
    let mut next = ep.clone();
    match asked {
        Some(r) => {
            next.state = State::NeedsOwner;
            next.ask_ref = Some(r);
            next.urgent = urgent;
            next.tries = 1;
            next.try_due = now + SECOND_TRY_SECS;
            next.next_try_at = sleep.map_or(next.try_due, |s| s.hold(next.try_due));
        }
        None => {
            next.state = State::Idle;
            next.ask_ref = None;
            next.tries = 0;
        }
    }
    next
}

#[cfg(test)]
mod eval;
#[cfg(test)]
mod tests;
