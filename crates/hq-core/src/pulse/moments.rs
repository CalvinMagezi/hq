//! The three moments HQ reaches out about work the owner walked away from: when it is done, when it
//! is truly blocked, and once a day as a summary. Nothing else buzzes.
//!
//! * **Done**: helpers finished since HQ last spoke, nothing is running and the owner is away. One
//!   turn says the outcome.
//! * **Blocked** is a card in Needs you, and the card's own first push is the whole of it. The pulse
//!   does not repeat it; the next morning's summary counts it.
//! * **Once a day**: one message, whether or not the owner is here.
//!
//! Work under a charter and a walk-away stay silent. The one summary raised when either ends
//! (`hq_tools::charter::tell_owner`) says what finished in it, so there is no "done" on top.

use super::{
    AWAY_SECS, Action, DEFAULT_GRACE_SECS, Daily, Episode, Facts, SECOND_TRY_SECS, State, Step,
    WAKE_LOST_SECS, Why, carry_on, next_try, nothing, start_turn,
};

/// "Done" turns in one away stretch. Each needs a helper that finished since the last one, so this
/// only stops a runaway; what is left over is in the morning's summary.
pub const MAX_DONE: u32 = 8;

/// The one decision of a pass when HQ keeps to the three moments.
pub fn plan(ep: &Episode, f: &Facts) -> Step {
    let mut next = ep.clone();
    let seen = f.owner_last_seen.unwrap_or(0);
    if seen > ep.owner_seen_at {
        next = Episode::fresh(seen, &ep.hash);
        return nothing(next, Why::OwnerHere);
    }
    if ep.state == State::Waking {
        if f.now - ep.waking_since < WAKE_LOST_SECS {
            return nothing(next, Why::Waking);
        }
        next.state = State::Idle;
        return nothing(next, Why::NoOpenWork);
    }
    // A ladder or a dormant stretch from before the owner chose the three moments ends here.
    next.state = State::Idle;
    next.ask_ref = None;
    next.tries = 0;

    let asleep = f.sleep.is_some_and(|s| s.contains(f.now));
    if f.daily.is_due() && !f.live.chat_turn && !asleep && !f.walk_away {
        let plain = f.daily == Daily::Plain || f.lane_free_at.is_some_and(|at| at > f.now);
        if !plain {
            next.state = State::Waking;
            next.waking_since = f.now;
        }
        next.hash = f.hash.clone();
        return Step {
            action: Action::Daily { plain },
            next,
        };
    }
    let away = !f.looking && f.owner_last_seen.is_none_or(|at| f.now - at >= AWAY_SECS);
    if !away {
        return nothing(next, Why::OwnerHere);
    }
    if f.asks.defaults > 0 && f.now >= defaults_due(ep, f) && f.now >= ep.next_try_at {
        // If an answer does not take, the next go is a grace period later and not the next pass.
        next.next_try_at = f.now + DEFAULT_GRACE_SECS;
        return Step {
            action: Action::TakeDefaults,
            next,
        };
    }
    if f.live.any() {
        return nothing(next, Why::LiveWork);
    }
    if let Some(charter) = f.charter {
        return carry_on(ep, f, charter, next);
    }
    // The summary raised when the walk-away ends says what finished in it.
    if f.walk_away {
        return nothing(next, Why::WalkAway);
    }
    if f.open.finished_unseen == 0 {
        let why = if f.open.any() {
            Why::LeftForSummary
        } else {
            Why::NoOpenWork
        };
        return nothing(next, why);
    }
    // The end of a long job at night is in the morning's summary, never a message just before it.
    if asleep {
        return nothing(next, Why::Sleeping);
    }
    if f.daily == Daily::Soon {
        return nothing(next, Why::LeftForSummary);
    }
    if ep.wraps >= MAX_DONE {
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

/// When waiting asks with a reversible default are answered with it: as long after the newest of
/// them as three unanswered tries and the grace used to take, with sleep hours held out.
fn defaults_due(ep: &Episode, f: &Facts) -> i64 {
    let hold = |ts: i64| f.sleep.map_or(ts, |s| s.hold(ts));
    let second = hold(f.asks.newest_default.max(ep.owner_seen_at)) + SECOND_TRY_SECS;
    let (_, third) = next_try(second, hold(second), f.sleep);
    third + DEFAULT_GRACE_SECS
}

#[cfg(test)]
mod tests;
