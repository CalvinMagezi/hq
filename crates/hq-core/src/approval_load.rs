//! How much of the owner's attention HQ's questions took: asks per helper-hour and pings per
//! away-hour. The pure half. `hq_db::approvals_census` gathers the counts, this turns them into
//! rates and one fixed sentence for the brief and the `approvals_census` tool.
//!
//! Counts and hours only. Nothing here carries a task title, a command or a path.
//!
//! Definitions, so a number can be compared across weeks:
//! - **ask**: one thing HQ put to the owner that needed an answer: an exact-call approval, a
//!   helper dialog alert, a sandbox grant the owner had to decide, or an `ask_owner` question.
//! - **helper-hour**: one hour that one helper session was alive, counted from its start to its
//!   last update (to now while it still runs), clipped to the window.
//! - **away-hour**: a clock hour of the window in which the owner sent no chat message and
//!   opened no inbox item. Sleeping counts as away.
//! - **ping**: an item that needed the owner and was raised in an away-hour. It counts what HQ
//!   raised, not what a phone buzzed, because the phone's own alerts are not recorded.

use serde::Serialize;

/// The window a brief reports on, in hours.
pub const BRIEF_WINDOW_HOURS: i64 = 24;
/// Helper time under this is too little to divide by: the rate would swing on one session.
pub const MIN_HELPER_HOURS: f64 = 0.5;
/// Away time under this is too little to divide by.
pub const MIN_AWAY_HOURS: u32 = 1;

/// The raw counts for one window.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct ApprovalLoad {
    /// Length of the window in hours.
    pub window_hours: i64,
    /// Asks raised in the window (see the module note).
    pub asks: usize,
    /// Hours helpers were alive in the window, summed over sessions.
    pub helper_hours: f64,
    /// Hours of the window in which the owner was away.
    pub away_hours: u32,
    /// Items that needed the owner and were raised while they were away.
    pub pings: usize,
}

impl ApprovalLoad {
    /// Asks per helper-hour, or `None` when helpers ran too little to say.
    pub fn asks_per_helper_hour(&self) -> Option<f64> {
        (self.helper_hours >= MIN_HELPER_HOURS).then(|| self.asks as f64 / self.helper_hours)
    }

    /// Pings per away-hour, or `None` when the owner was hardly away.
    pub fn pings_per_away_hour(&self) -> Option<f64> {
        (self.away_hours >= MIN_AWAY_HOURS).then(|| self.pings as f64 / f64::from(self.away_hours))
    }

    /// Nothing asked and nothing pinged: a quiet window has no line.
    pub fn is_quiet(&self) -> bool {
        self.asks == 0 && self.pings == 0
    }

    /// The morning card's words: the two counts and no rates, short enough for one row.
    pub fn brief_line(&self) -> Option<String> {
        if self.is_quiet() {
            return None;
        }
        let mut said = Vec::new();
        if self.asks > 0 {
            said.push(format!(
                "HQ asked you {} in the past day",
                plural(self.asks, "thing")
            ));
        }
        if self.pings > 0 {
            said.push(format!(
                "{} came while you were away",
                plural(self.pings, "notice")
            ));
        }
        Some(said.join(". "))
    }

    /// One fixed sentence with both rates, or `None` for a quiet window.
    ///
    /// "Past 24 h: 14 asks over 6.5 helper-hours (2.2 an hour), 3 pings in 9 hours away (0.3 an hour)"
    pub fn line(&self) -> Option<String> {
        if self.is_quiet() {
            return None;
        }
        let asks = match self.asks_per_helper_hour() {
            Some(rate) => format!(
                "{} over {} helper-hours ({} an hour)",
                plural(self.asks, "ask"),
                hours(self.helper_hours),
                rate_text(rate)
            ),
            None => plural(self.asks, "ask"),
        };
        let pings = match self.pings_per_away_hour() {
            Some(rate) => format!(
                "{} in {} away ({} an hour)",
                plural(self.pings, "ping"),
                plural(self.away_hours as usize, "hour"),
                rate_text(rate)
            ),
            None => plural(self.pings, "ping"),
        };
        Some(format!("Past {} h: {asks}, {pings}", self.window_hours))
    }

    /// The row's identity: it changes only when a number a person would notice changes.
    pub fn key(&self) -> String {
        format!(
            "load:{}:{}:{}",
            self.asks,
            self.pings,
            self.helper_hours.round() as i64
        )
    }
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

fn hours(h: f64) -> String {
    if (h - h.round()).abs() < 0.05 {
        format!("{}", h.round() as i64)
    } else {
        format!("{h:.1}")
    }
}

fn rate_text(rate: f64) -> String {
    if rate >= 10.0 {
        format!("{}", rate.round() as i64)
    } else {
        format!("{rate:.1}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(asks: usize, helper_hours: f64, away_hours: u32, pings: usize) -> ApprovalLoad {
        ApprovalLoad {
            window_hours: 24,
            asks,
            helper_hours,
            away_hours,
            pings,
        }
    }

    #[test]
    fn rates_divide_by_the_hours_and_refuse_a_tiny_denominator() {
        let l = load(14, 6.5, 9, 3);
        assert!((l.asks_per_helper_hour().unwrap() - 14.0 / 6.5).abs() < 1e-9);
        assert!((l.pings_per_away_hour().unwrap() - 1.0 / 3.0).abs() < 1e-9);
        assert_eq!(load(5, 0.2, 0, 1).asks_per_helper_hour(), None);
        assert_eq!(load(5, 0.2, 0, 1).pings_per_away_hour(), None);
    }

    #[test]
    fn the_line_names_both_rates() {
        assert_eq!(
            load(14, 6.5, 9, 3).line().unwrap(),
            "Past 24 h: 14 asks over 6.5 helper-hours (2.2 an hour), 3 pings in 9 hours away (0.3 an hour)"
        );
    }

    #[test]
    fn the_morning_row_is_two_plain_counts() {
        assert_eq!(
            load(14, 8.3, 24, 1).brief_line().unwrap(),
            "HQ asked you 14 things in the past day. 1 notice came while you were away"
        );
        assert_eq!(
            load(1, 0.0, 0, 0).brief_line().unwrap(),
            "HQ asked you 1 thing in the past day"
        );
        assert_eq!(
            load(0, 1.0, 9, 2).brief_line().unwrap(),
            "2 notices came while you were away"
        );
        assert_eq!(load(0, 3.0, 10, 0).brief_line(), None);
    }

    #[test]
    fn the_line_drops_a_rate_it_cannot_stand_behind() {
        assert_eq!(
            load(2, 0.0, 1, 1).line().unwrap(),
            "Past 24 h: 2 asks, 1 ping in 1 hour away (1.0 an hour)"
        );
        assert_eq!(
            load(1, 0.0, 0, 0).line().unwrap(),
            "Past 24 h: 1 ask, 0 pings"
        );
    }

    #[test]
    fn a_quiet_window_has_no_line() {
        assert_eq!(load(0, 3.0, 10, 0).line(), None);
    }

    #[test]
    fn the_key_ignores_the_decimals() {
        assert_eq!(load(4, 2.2, 3, 1).key(), load(4, 2.4, 5, 1).key());
        assert_ne!(load(4, 2.2, 3, 1).key(), load(5, 2.2, 3, 1).key());
    }
}
