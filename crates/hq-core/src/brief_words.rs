//! Words for two brief rows that read stored numbers: what each helper lane has left, and the one
//! line a morning notice says. Pure: no clock, no I/O, no model, and nothing but counts and lane
//! names, so the line is safe to push (`docs/BRIEFS.md`).

use serde::{Deserialize, Serialize};

/// Lanes named on the headroom row. The row is one line of at most `MAX_ROW_CHARS`.
pub const ROOM_LANES: usize = 3;

/// Which window of a lane a reading is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomWindow {
    FiveHour,
    Week,
    Month,
}

impl RoomWindow {
    fn words(self) -> &'static str {
        match self {
            RoomWindow::FiveHour => "5 h",
            RoomWindow::Week => "week",
            RoomWindow::Month => "month",
        }
    }
}

/// How the use so far compares with the window's own clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomPace {
    OnPace,
    /// Projected past the warn line at the reset.
    Ahead,
    /// The reading has no reset time, so no pace can be said.
    Unknown,
}

/// What one lane has left in the window that is closest to its limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneRoom {
    pub lane: String,
    pub used_percent: u8,
    pub window: RoomWindow,
    pub pace: RoomPace,
    /// The weekday the window resets (`Mon`), in the owner's own zone. Set only for a lane that is
    /// ahead of pace or past the warn line, where the reset is the news.
    pub resets: Option<String>,
}

fn lane_name(lane: &str) -> String {
    let mut c = lane.chars();
    match c.next() {
        Some(first) => first.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn one(r: &LaneRoom) -> String {
    let mut s = format!(
        "{} {}% of {}",
        lane_name(&r.lane),
        r.used_percent,
        r.window.words()
    );
    match r.pace {
        RoomPace::OnPace => s.push_str(", on pace"),
        RoomPace::Ahead => s.push_str(", ahead of pace"),
        RoomPace::Unknown => {}
    }
    if let Some(day) = &r.resets {
        s.push_str(&format!(", resets {day}"));
    }
    s
}

/// The headroom row: the busiest lanes first, joined with semicolons. `None` when no lane has a
/// fresh reading with a percentage, so a lane HQ cannot read is never shown as empty.
pub fn room_text(rooms: &[LaneRoom]) -> Option<String> {
    if rooms.is_empty() {
        return None;
    }
    let mut sorted: Vec<&LaneRoom> = rooms.iter().collect();
    sorted.sort_by(|a, b| {
        b.used_percent
            .cmp(&a.used_percent)
            .then_with(|| a.lane.cmp(&b.lane))
    });
    let shown: Vec<String> = sorted.iter().take(ROOM_LANES).map(|r| one(r)).collect();
    Some(shown.join("; "))
}

/// A row key that changes when a lane moves ten points or changes its pace, not on every percent.
pub fn room_key(rooms: &[LaneRoom]) -> String {
    let mut parts: Vec<String> = rooms
        .iter()
        .map(|r| format!("{}{}{:?}", r.lane, r.used_percent / 10, r.pace))
        .collect();
    parts.sort();
    format!("room:{}", parts.join(","))
}

/// What a morning notice counts. Each number is already limited to what the brief shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NoticeCounts {
    /// Requests, tasks waiting for the owner and tasks in review.
    pub decisions: usize,
    /// Helpers that failed.
    pub failed: usize,
    /// Computers that stopped answering.
    pub silent_computers: usize,
}

/// The one line a notice says, or `None` when there is no decision and no failure to name.
pub fn notice_line(c: &NoticeCounts) -> Option<String> {
    let mut parts = Vec::new();
    if c.decisions > 0 {
        parts.push(format!(
            "{} {}",
            c.decisions,
            if c.decisions == 1 {
                "decision"
            } else {
                "decisions"
            }
        ));
    }
    if c.failed > 0 {
        parts.push(format!(
            "{} {} failed",
            c.failed,
            if c.failed == 1 { "helper" } else { "helpers" }
        ));
    }
    if c.silent_computers > 0 {
        parts.push(format!(
            "{} {} not answering",
            c.silent_computers,
            if c.silent_computers == 1 {
                "computer"
            } else {
                "computers"
            }
        ));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(lane: &str, used: u8, pace: RoomPace, resets: Option<&str>) -> LaneRoom {
        LaneRoom {
            lane: lane.into(),
            used_percent: used,
            window: RoomWindow::Week,
            pace,
            resets: resets.map(str::to_string),
        }
    }

    #[test]
    fn the_busiest_lane_comes_first_and_only_the_pressed_one_names_its_reset() {
        let rows = [
            room("claude", 42, RoomPace::OnPace, None),
            room("codex", 97, RoomPace::Ahead, Some("Mon")),
        ];
        assert_eq!(
            room_text(&rows).unwrap(),
            "Codex 97% of week, ahead of pace, resets Mon; Claude 42% of week, on pace"
        );
    }

    #[test]
    fn at_most_three_lanes_are_named() {
        let rows: Vec<LaneRoom> = (0..5)
            .map(|n| room(&format!("lane{n}"), 10 + n as u8, RoomPace::OnPace, None))
            .collect();
        let text = room_text(&rows).unwrap();
        assert_eq!(text.matches(';').count(), ROOM_LANES - 1);
        assert!(text.starts_with("Lane4"));
    }

    #[test]
    fn no_reading_is_no_row_and_an_unknown_pace_says_nothing_about_pace() {
        assert_eq!(room_text(&[]), None);
        let text = room_text(&[room("copilot", 20, RoomPace::Unknown, None)]).unwrap();
        assert_eq!(text, "Copilot 20% of week");
    }

    #[test]
    fn the_key_moves_by_tens_and_with_pace_but_not_by_one_percent() {
        let a = [room("claude", 41, RoomPace::OnPace, None)];
        let b = [room("claude", 43, RoomPace::OnPace, None)];
        let c = [room("claude", 51, RoomPace::OnPace, None)];
        let d = [room("claude", 43, RoomPace::Ahead, None)];
        assert_eq!(room_key(&a), room_key(&b));
        assert_ne!(room_key(&a), room_key(&c));
        assert_ne!(room_key(&b), room_key(&d));
    }

    #[test]
    fn a_notice_says_numbers_and_nothing_else() {
        let c = NoticeCounts {
            decisions: 2,
            failed: 1,
            silent_computers: 0,
        };
        assert_eq!(notice_line(&c).unwrap(), "2 decisions, 1 helper failed");
        let one = NoticeCounts {
            decisions: 1,
            failed: 0,
            silent_computers: 2,
        };
        assert_eq!(
            notice_line(&one).unwrap(),
            "1 decision, 2 computers not answering"
        );
        assert_eq!(notice_line(&NoticeCounts::default()), None);
    }
}
