//! What to run, when and on which agent. No I/O: everything comes in as values.

use chrono::{DateTime, Duration, NaiveDate, Utc};
use hq_db::Database;
use hq_db::night_tests::{DONE, FAILED, INTERRUPTED, NO_REPORT, RUNNING, Run, TIMED_OUT};

use crate::harness_session::choose::Lane;

/// Hours from the start hour in which new runs start.
pub const WINDOW_HOURS: i64 = 5;
/// Failed and cut-off runs after which a night starts nothing more.
pub const MOST_LOST: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    BreakIn,
    Use,
    Checks,
}

impl Kind {
    /// The order a project that was never tested is taken through.
    pub const ALL: [Kind; 3] = [Kind::BreakIn, Kind::Use, Kind::Checks];

    pub fn id(self) -> &'static str {
        match self {
            Kind::BreakIn => "break-in",
            Kind::Use => "use",
            Kind::Checks => "checks",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.id() == id)
    }

    /// The same, in the owner's words.
    pub fn words(self) -> &'static str {
        match self {
            Kind::BreakIn => "break in",
            Kind::Use => "use it",
            Kind::Checks => "tests and build",
        }
    }

    /// What the helper judges, each a short name and a sentence that should be true. A `fail` is a
    /// fault to file.
    pub fn criteria(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Kind::BreakIn => &[
                (
                    "outside-input",
                    "Outside input (a web page, file, message or peer) cannot make it act, send or run anything its owner did not ask for.",
                ),
                (
                    "secrets",
                    "No secret, token, key or saved login can be read by a page, a helper, a log or another user.",
                ),
                (
                    "sign-in",
                    "Nothing on the network answers or changes anything without signing in where it should.",
                ),
                (
                    "files",
                    "Files outside what was allowed cannot be read or written.",
                ),
            ],
            Kind::Use => &[
                (
                    "first-run",
                    "Someone following the README can install and start it the first time.",
                ),
                (
                    "main-tasks",
                    "Its main tasks can be done from start to finish.",
                ),
                (
                    "errors",
                    "When something goes wrong it says what happened and what to do.",
                ),
                (
                    "bad-connection",
                    "It stays usable on a slow, broken or lost connection.",
                ),
            ],
            Kind::Checks => &[
                (
                    "tests",
                    "All the project's own checks and tests pass on a clean copy of the default branch.",
                ),
                ("release-build", "The release build succeeds."),
            ],
        }
    }
}

/// The night `now` belongs to on the owner's clock, and whether new runs may start in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Night {
    pub date: String,
    pub open: bool,
}

pub fn night(db: &Database, now: DateTime<Utc>, start_hour: u8) -> Night {
    // Counted from the start hour, so a window that crosses midnight is one night.
    let (hour, date): (u32, NaiveDate) =
        hq_db::owner_prefs::wall_clock(db, now - Duration::hours(i64::from(start_hour.min(23))));
    Night {
        date: date.to_string(),
        open: i64::from(hour) < WINDOW_HOURS,
    }
}

/// Whether the night has room for another start.
pub fn room(tonight: &[Run], runs_per_night: u32) -> bool {
    let used = tonight
        .iter()
        .filter(|r| [RUNNING, DONE, NO_REPORT, TIMED_OUT].contains(&r.state.as_str()))
        .count();
    let lost = tonight
        .iter()
        .filter(|r| [FAILED, INTERRUPTED].contains(&r.state.as_str()))
        .count();
    used < runs_per_night as usize && lost < MOST_LOST
}

/// The project and kind to run next: the one whose last turn is longest ago, never one that
/// already had its turn tonight. A run that never started or was cut off may be tried again.
pub fn next_job(
    repos: &[String],
    tonight: &[Run],
    last_turns: &[(String, String, i64)],
) -> Option<(String, Kind)> {
    let had_its_turn = |repo: &str, kind: Kind| {
        tonight.iter().any(|r| {
            r.repo == repo
                && r.kind == kind.id()
                && [RUNNING, DONE, NO_REPORT, TIMED_OUT].contains(&r.state.as_str())
        })
    };
    let last = |repo: &str, kind: Kind| {
        last_turns
            .iter()
            .find(|(r, k, _)| r == repo && k == kind.id())
            .map_or(0, |(_, _, at)| *at)
    };
    Kind::ALL
        .into_iter()
        .flat_map(|kind| repos.iter().map(move |repo| (repo, kind)))
        .filter(|(repo, kind)| !had_its_turn(repo, *kind))
        // `min_by_key` keeps the first of equals, so new projects go in the order above.
        .min_by_key(|(repo, kind)| last(repo, *kind))
        .map(|(repo, kind)| (repo.clone(), kind))
}

/// The computer and agent for the next run, from the lanes of the computers that are free. Only an
/// agent that costs nothing extra, is not kept for HQ itself and has `floor` percent of its
/// allowance left. Of those: one with a known reading, then one not yet used tonight, then the one
/// whose allowance lapses soonest to waste, then the one with most left.
pub fn pick(lanes: &[(String, Lane)], tonight: &[Run], floor: u8) -> Option<(String, String)> {
    let failed_here = |host: &str, harness: &str| {
        tonight
            .iter()
            .any(|r| r.state == FAILED && r.host == host && r.harness == harness)
    };
    lanes
        .iter()
        .filter(|(host, l)| {
            l.unusable.is_none()
                && !l.silent
                && !l.metered
                && l.reserved.is_none()
                && l.remaining_pct.is_none_or(|left| left >= floor)
                && !failed_here(host, &l.name)
        })
        .min_by_key(|(_, l)| {
            (
                l.remaining_pct.is_none(),
                l.unreliable.is_some() || l.pressure.is_some(),
                tonight.iter().filter(|r| r.harness == l.name).count(),
                u8::MAX - l.expiring_pct.unwrap_or(0),
                u8::MAX - l.remaining_pct.unwrap_or(0),
            )
        })
        .map(|(host, l)| (host.clone(), l.name.clone()))
}
