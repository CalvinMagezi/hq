//! What a charter does when a lane's allowance runs low: the never-stuck ladder (design 6.3).
//!
//! HQ runs mostly on subscription helpers whose dollar cost it cannot see, so a charter's limit is
//! the lane's own allowance, never a dollar cap. Running low moves, re-weights or queues the work
//! and tells the owner once. It does not stop. Pure: the caller reads the stored quota samples (no
//! host or vendor call) and passes each lane's room in as a [`Room`].
//!
//! The ladder, in order:
//!
//! 1. Route to a lane that has room: known room first, then lanes HQ cannot meter (judged on its
//!    own ledger), then lanes already past the owner's reserve, then metered lanes, last.
//! 2. Re-weight: run heavy work as standard.
//! 3. A helper a vendor refused mid-run is handed to another lane.
//! 4. Queue with a timed wake at the earliest reset (stored as `next_wake_at`; nothing polls).
//! 5. Tell the owner once.
//! 6. Ask only when every lane is blocked and the charter's end time would be missed.

use chrono::{DateTime, Utc};

/// How much room one lane has for a charter's work, from its stored quota samples.
#[derive(Debug, Clone, PartialEq)]
pub enum Room {
    /// A fresh reading shows room, and use at the reset stays inside the charter's pace.
    Known,
    /// No balance can be read (Pi, Kimi, Qwen, Cursor, a stale reading): allowed, ranked after
    /// lanes with known room.
    Unknown,
    /// A budget window is projected past the charter's line (warn minus the owner's reserve). The
    /// lane still takes work, after the lanes with room.
    Pressed(String),
    /// At the block line until `resets_at`; `None` when no reset time is known.
    Blocked(Option<DateTime<Utc>>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct LaneRoom {
    pub name: String,
    pub room: Room,
    /// Paid by the call (an API key, OpenRouter, Copilot past its allowance), not by a plan.
    pub metered: bool,
}

#[derive(Debug, Clone)]
pub struct Input<'a> {
    pub lanes: &'a [LaneRoom],
    /// The work is heavy, so running it as standard is a step before waiting.
    pub heavy: bool,
    /// A vendor refused a helper mid-run: its own lane is marked blocked in `lanes`.
    pub helper_refused: bool,
    pub now: DateTime<Utc>,
    /// When the charter ends: waiting past it would miss the deadline.
    pub ends_at: DateTime<Utc>,
    /// Metered use so far in this charter, and the owner's soft line for it, in US cents.
    pub metered_spent_cents: i64,
    pub metered_soft_cents: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Start the work on this lane. `metered` is set when it is a metered lane, which the return
    /// card must say. `pressed` when it is past the owner's reserve.
    Route {
        lane: String,
        metered: bool,
        pressed: bool,
    },
    /// Run the slice as standard instead of heavy, or split it, then plan again.
    Reweight,
    /// A refused helper moves to this lane (`harness_session_handover`).
    HandOver { to: String },
    /// Queue it with a timed wake at the earliest reset.
    Wait { until: DateTime<Utc> },
    /// Every lane is blocked and the end time would be missed: ask the owner (`ask_owner`).
    Ask,
}

impl Step {
    /// The one line for the return card or brief, or `None` when nothing needs saying. `when`
    /// formats a time in the owner's own zone.
    pub fn line(&self, when: &dyn Fn(DateTime<Utc>) -> String) -> Option<String> {
        match self {
            Step::Route {
                lane,
                metered: true,
                ..
            } => Some(format!(
                "Every plan lane was out of room, so HQ used {lane}, which is paid by the call."
            )),
            Step::Route { .. } => None,
            Step::Reweight => {
                Some("Heavy work ran as standard because the strong lanes are full.".into())
            }
            Step::HandOver { to } => Some(format!(
                "A helper hit its vendor's limit and was handed to {to}."
            )),
            Step::Wait { until } => Some(format!(
                "Every lane is out of room. The work waits for the first reset, {}.",
                when(*until)
            )),
            Step::Ask => Some(
                "Every lane is out of room and the charter would end before one resets.".into(),
            ),
        }
    }
}

fn rank(l: &LaneRoom) -> Option<u8> {
    Some(match (&l.room, l.metered) {
        (Room::Blocked(_), _) => return None,
        (Room::Known, false) => 0,
        (Room::Unknown, false) => 1,
        (Room::Pressed(_), false) => 2,
        // A metered lane is the last fallback, whatever room it reads.
        (_, true) => 3,
    })
}

/// The earliest reset among the lanes that are blocked.
pub fn earliest_reset(lanes: &[LaneRoom], now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    lanes
        .iter()
        .filter_map(|l| match l.room {
            Room::Blocked(Some(at)) if at > now => Some(at),
            _ => None,
        })
        .min()
}

/// The next step of the ladder. Never refuses and never stops the charter: the worst answers are
/// a timed wait and one question.
pub fn plan(i: &Input<'_>) -> Step {
    let past_soft = i
        .metered_soft_cents
        .is_some_and(|soft| i.metered_spent_cents >= soft);
    let usable = |l: &&LaneRoom| rank(l).is_some() && !(l.metered && past_soft);
    let best = i
        .lanes
        .iter()
        .filter(usable)
        .min_by_key(|l| rank(l).unwrap_or(u8::MAX));
    if let Some(l) = best {
        if i.helper_refused {
            return Step::HandOver { to: l.name.clone() };
        }
        return Step::Route {
            lane: l.name.clone(),
            metered: l.metered,
            pressed: matches!(l.room, Room::Pressed(_)),
        };
    }
    if i.heavy {
        return Step::Reweight;
    }
    match earliest_reset(i.lanes, i.now) {
        Some(until) if until < i.ends_at => Step::Wait { until },
        _ => Step::Ask,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    fn t(h: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 20, 0, 0, 0).unwrap() + Duration::hours(h)
    }

    fn lane(name: &str, room: Room, metered: bool) -> LaneRoom {
        LaneRoom {
            name: name.into(),
            room,
            metered,
        }
    }

    fn input<'a>(lanes: &'a [LaneRoom]) -> Input<'a> {
        Input {
            lanes,
            heavy: false,
            helper_refused: false,
            now: t(0),
            ends_at: t(8),
            metered_spent_cents: 0,
            metered_soft_cents: None,
        }
    }

    fn routed(s: &Step) -> &str {
        match s {
            Step::Route { lane, .. } | Step::HandOver { to: lane } => lane,
            other => panic!("not a route: {other:?}"),
        }
    }

    #[test]
    fn known_room_beats_unknown_beats_pressed_beats_metered() {
        let lanes = [
            lane("api", Room::Known, true),
            lane("claude", Room::Pressed("week at 70%".into()), false),
            lane("pi", Room::Unknown, false),
            lane("codex", Room::Known, false),
        ];
        assert_eq!(routed(&plan(&input(&lanes))), "codex");
        let no_known = [lanes[0].clone(), lanes[1].clone(), lanes[2].clone()];
        assert_eq!(routed(&plan(&input(&no_known))), "pi");
        let pressed_and_api = [lanes[0].clone(), lanes[1].clone()];
        let s = plan(&input(&pressed_and_api));
        assert_eq!(
            s,
            Step::Route {
                lane: "claude".into(),
                metered: false,
                pressed: true
            }
        );
    }

    #[test]
    fn a_weekly_window_past_the_reserve_moves_work_to_another_lane_and_does_not_stop() {
        let lanes = [
            lane(
                "codex",
                Room::Pressed("week at 62%, heading for 71%".into()),
                false,
            ),
            lane("claude", Room::Known, false),
        ];
        assert_eq!(routed(&plan(&input(&lanes))), "claude");
        // With nothing else, the pressed lane still takes the work.
        let alone = [lanes[0].clone()];
        assert_eq!(routed(&plan(&input(&alone))), "codex");
    }

    #[test]
    fn a_metered_lane_is_last_and_is_reported() {
        let lanes = [lane("api", Room::Known, true)];
        let s = plan(&input(&lanes));
        assert!(matches!(s, Step::Route { metered: true, .. }));
        let line = s.line(&|d| d.to_string()).unwrap();
        assert!(line.contains("paid by the call"), "{line}");
        let plan_lane = [
            lane("claude", Room::Known, false),
            lane("api", Room::Known, true),
        ];
        assert_eq!(routed(&plan(&input(&plan_lane))), "claude");
    }

    #[test]
    fn the_metered_soft_line_moves_work_back_instead_of_stopping_it() {
        let lanes = [
            lane("claude", Room::Blocked(Some(t(3))), false),
            lane("api", Room::Known, true),
        ];
        let mut i = input(&lanes);
        i.metered_soft_cents = Some(500);
        i.metered_spent_cents = 100;
        assert_eq!(routed(&plan(&i)), "api");
        i.metered_spent_cents = 500;
        // Past the line the metered lane is out: the work waits for the plan lane's reset.
        assert_eq!(plan(&i), Step::Wait { until: t(3) });
    }

    #[test]
    fn all_lanes_blocked_queues_with_a_wake_at_the_earliest_reset_and_says_so_once() {
        let lanes = [
            lane("claude", Room::Blocked(Some(t(5))), false),
            lane("codex", Room::Blocked(Some(t(2))), false),
            lane("pi", Room::Blocked(None), false),
        ];
        let s = plan(&input(&lanes));
        assert_eq!(s, Step::Wait { until: t(2) });
        let line = s.line(&|d| format!("{d}")).unwrap();
        assert!(line.contains("waits for the first reset"), "{line}");
    }

    #[test]
    fn the_owner_is_asked_only_when_the_deadline_would_be_missed() {
        let lanes = [lane("claude", Room::Blocked(Some(t(30))), false)];
        assert_eq!(plan(&input(&lanes)), Step::Ask);
        let no_time_known = [lane("claude", Room::Blocked(None), false)];
        assert_eq!(plan(&input(&no_time_known)), Step::Ask);
        // A reset in the past is not a wake: it is already open or unknown.
        let stale = [lane("claude", Room::Blocked(Some(t(-1))), false)];
        assert_eq!(plan(&input(&stale)), Step::Ask);
    }

    #[test]
    fn heavy_work_is_reweighted_before_it_waits() {
        let lanes = [lane("claude", Room::Blocked(Some(t(2))), false)];
        let mut i = input(&lanes);
        i.heavy = true;
        assert_eq!(plan(&i), Step::Reweight);
        i.heavy = false;
        assert_eq!(plan(&i), Step::Wait { until: t(2) });
    }

    #[test]
    fn a_refused_helper_is_handed_over_not_failed() {
        let lanes = [
            lane("codex", Room::Blocked(Some(t(4))), false),
            lane("claude", Room::Known, false),
        ];
        let mut i = input(&lanes);
        i.helper_refused = true;
        assert_eq!(
            plan(&i),
            Step::HandOver {
                to: "claude".into()
            }
        );
        let none = [lanes[0].clone()];
        let mut i = input(&none);
        i.helper_refused = true;
        assert_eq!(plan(&i), Step::Wait { until: t(4) });
    }
}
