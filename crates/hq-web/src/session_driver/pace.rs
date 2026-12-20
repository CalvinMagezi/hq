//! What paces driver turns on one helper. There is no fixed number of turns a day: the helper's
//! own lane allowance and the driver's guards (an instruction budget, a stop after finished turns
//! with no new tool activity) decide. Two things still hold a turn back, and the notice says which:
//! the helper's lane is out of allowance (a turn sent now would only run into the block, and the
//! lane's own reset or a handover moves the work), and a runaway backstop far above any real day.

use hq_db::harness_sessions_registry::HarnessSessionRow;
use hq_tools::lane_gate::{self, Verdict};

use crate::WsState;

/// Driver turns one session may get in a rolling day before something is plainly wrong: an agent
/// that finishes every instruction at once and a driver that keeps answering. A guard against a
/// loop, not a budget. The instruction budget (default 8 per Drive) and the no-progress stop end
/// a healthy session's Drive long before this, and a person's day never reaches it.
pub(super) const RUNAWAY_TURNS_PER_DAY: i64 = 480;

/// Why a driver turn is held back for a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Hold {
    /// The helper's lane has no allowance left until its window resets.
    LaneOutOfAllowance,
    /// The runaway backstop was reached.
    Runaway,
}

impl Hold {
    /// The sentence the chat reads, fixed text (pane text is untrusted).
    pub(super) fn words(&self) -> String {
        match self {
            Hold::LaneOutOfAllowance => {
                "Nothing was sent: this helper's lane is out of allowance until its window resets, so a turn now would only run into the block. HQ carries on when the lane has room, or hands the work to another lane first.".to_string()
            }
            Hold::Runaway => format!(
                "Nothing was sent: Drive is paused for this session because HQ already took {RUNAWAY_TURNS_PER_DAY} driver turns on it in the last day, which is a loop and not work. It resumes as the day rolls over."
            ),
        }
    }
}

/// The hold on a session's driver turns, from its turns in the last day and its lane's verdict.
/// Pure so the order is tested without a database: a lane with no allowance is named first, since
/// it is the cause the owner can act on.
pub(super) fn hold(turns_today: i64, lane_blocked: bool) -> Option<Hold> {
    if lane_blocked {
        Some(Hold::LaneOutOfAllowance)
    } else if turns_today >= RUNAWAY_TURNS_PER_DAY {
        Some(Hold::Runaway)
    } else {
        None
    }
}

/// Whether the quota readings say this session's lane is blocked now. A helper whose lane has no
/// reading (not metered, never read, stale) is not blocked: nothing is guessed from old numbers.
fn lane_blocked(state: &WsState, row: &HarnessSessionRow) -> bool {
    let Ok(cfg) = hq_core::config::HqConfig::load_cached() else {
        return false;
    };
    let Some(lane) = lane_gate::lane_for(&cfg.agent_host, &row.harness) else {
        return false;
    };
    let stored = state
        .db
        .with_conn(hq_db::lane_quota_samples::latest_per_lane)
        .unwrap_or_default();
    matches!(
        lane_gate::check(&cfg.quota, &stored, &row.host, &lane, chrono::Utc::now()),
        Verdict::Block(_)
    )
}

/// The hold on this session's driver turns right now, if any.
pub(super) fn held(state: &WsState, row: &HarnessSessionRow) -> Option<Hold> {
    hold(
        super::drive_turns_today(state, &row.id),
        lane_blocked(state, row),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_busy_day_is_not_held() {
        // The old fixed cap was 48 a day; a session a person is steering all day passes it.
        assert_eq!(hold(48, false), None);
        assert_eq!(hold(200, false), None);
    }

    #[test]
    fn the_runaway_backstop_holds_at_its_line() {
        assert_eq!(hold(RUNAWAY_TURNS_PER_DAY - 1, false), None);
        assert_eq!(hold(RUNAWAY_TURNS_PER_DAY, false), Some(Hold::Runaway));
    }

    #[test]
    fn a_lane_out_of_allowance_holds_and_is_named_first() {
        assert_eq!(hold(0, true), Some(Hold::LaneOutOfAllowance));
        assert_eq!(
            hold(RUNAWAY_TURNS_PER_DAY, true),
            Some(Hold::LaneOutOfAllowance)
        );
        assert!(
            Hold::LaneOutOfAllowance
                .words()
                .contains("out of allowance")
        );
    }
}
