//! When a routine is due, in the owner's own zone. Pure: every function takes `now` and the times
//! it works from, so tests drive it with fixed instants. No database, no clock.

use anyhow::{Result, bail};
use chrono::{Datelike, Duration, NaiveTime, TimeZone, Timelike};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::reminders::schedule::resolve_wall_clock;

/// Shortest gap between two runs of an interval rule. A run is a model call on the owner's spend.
pub const MIN_EVERY_MINUTES: u32 = 15;
pub const MAX_EVERY_MINUTES: u32 = 7 * 24 * 60;
const MAX_TIMES: usize = 6;
/// How far back a clock rule looks for missed runs. Past this a long downtime counts as this many
/// days of runs, which is more than anyone needs said.
const LOOKBACK_DAYS: i64 = 62;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Schedule {
    /// At these times of day (`HH:MM`), on these days (1 Monday to 7 Sunday; empty is every day).
    Clock {
        times: Vec<String>,
        #[serde(default)]
        days: Vec<u8>,
    },
    /// Every N minutes, counted from when the rule was made, edited or resumed.
    Every { minutes: u32 },
}

/// The planned runs that are overdue: the newest one, and how many earlier ones it stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Due {
    pub planned_at: i64,
    pub folded: i64,
}

fn parse_time(text: &str) -> Result<NaiveTime> {
    let t = text.trim();
    NaiveTime::parse_from_str(t, "%H:%M")
        .or_else(|_| NaiveTime::parse_from_str(t, "%-H:%M"))
        .map_err(|_| anyhow::anyhow!("a time of day looks like 07:00 (24-hour); got '{text}'"))
}

/// Times of day from `07:00` or `07:00, 18:30`: validated, sorted, without repeats.
pub fn parse_times(text: &str) -> Result<Vec<String>> {
    let mut times: Vec<NaiveTime> = text
        .split(',')
        .filter(|p| !p.trim().is_empty())
        .map(parse_time)
        .collect::<Result<_>>()?;
    if times.is_empty() {
        bail!("give at least one time of day, such as at: \"07:00\"");
    }
    times.sort();
    times.dedup();
    if times.len() > MAX_TIMES {
        bail!("at most {MAX_TIMES} times of day per routine");
    }
    Ok(times
        .iter()
        .map(|t| t.format("%H:%M").to_string())
        .collect())
}

/// 1 (Monday) to 7 (Sunday) from a name (`mon`, `Monday`) or the number itself.
pub(crate) fn day_number(name: &str) -> Option<u8> {
    let n = name.trim().to_lowercase();
    if let Ok(d) = n.parse::<u8>() {
        return (1..=7).contains(&d).then_some(d);
    }
    ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
        .iter()
        .position(|d| n.starts_with(d))
        .map(|i| i as u8 + 1)
}

/// Days from `daily`, `weekdays`, `weekends` or names or numbers (`mon,wed,fri`, `1,3,5`).
/// An empty list means every day.
pub fn parse_days(text: &str) -> Result<Vec<u8>> {
    let t = text.trim().to_lowercase();
    match t.as_str() {
        "" | "daily" | "every day" | "everyday" | "all" => return Ok(Vec::new()),
        "weekdays" | "weekday" => return Ok(vec![1, 2, 3, 4, 5]),
        "weekends" | "weekend" => return Ok(vec![6, 7]),
        _ => {}
    }
    let mut days: Vec<u8> = t
        .split(',')
        .map(|d| {
            day_number(d).ok_or_else(|| {
                anyhow::anyhow!(
                    "days is daily, weekdays, weekends or names like mon,wed,fri; got '{d}'"
                )
            })
        })
        .collect::<Result<_>>()?;
    days.sort_unstable();
    days.dedup();
    Ok(if days.len() == 7 { Vec::new() } else { days })
}

impl Schedule {
    /// From a tool call's words: `at` (and `days`) for a clock rule, `every_minutes` for an
    /// interval. Exactly one of the two.
    pub fn from_words(
        at: Option<&str>,
        days: Option<&str>,
        every_minutes: Option<i64>,
    ) -> Result<Self> {
        match (at, every_minutes) {
            (Some(_), Some(_)) => bail!("give at (with days) or every_minutes, not both"),
            (None, None) => bail!("say when: at (a time of day, with days) or every_minutes"),
            (Some(at), None) => Ok(Self::Clock {
                times: parse_times(at)?,
                days: parse_days(days.unwrap_or(""))?,
            }),
            (None, Some(m)) => {
                if days.is_some_and(|d| !d.trim().is_empty()) {
                    bail!("days goes with at; an every_minutes rule runs on every day");
                }
                let minutes = u32::try_from(m)
                    .ok()
                    .filter(|m| (MIN_EVERY_MINUTES..=MAX_EVERY_MINUTES).contains(m))
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "every_minutes must be between {MIN_EVERY_MINUTES} and {MAX_EVERY_MINUTES}"
                        )
                    })?;
                Ok(Self::Every { minutes })
            }
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn parse(json: &str) -> Result<Self> {
        let rule: Self = serde_json::from_str(json)?;
        match &rule {
            Self::Clock { times, days } => {
                for t in times {
                    parse_time(t)?;
                }
                if times.is_empty() || days.iter().any(|d| !(1..=7).contains(d)) {
                    bail!("a clock routine needs times, and days between 1 and 7");
                }
            }
            Self::Every { minutes } => {
                if !(MIN_EVERY_MINUTES..=MAX_EVERY_MINUTES).contains(minutes) {
                    bail!("every_minutes is out of range");
                }
            }
        }
        Ok(rule)
    }

    /// The rule in the words the owner would use.
    pub fn describe(&self) -> String {
        match self {
            Self::Every { minutes } if minutes % 60 == 0 && *minutes >= 60 => {
                let h = minutes / 60;
                if h == 1 {
                    "every hour".to_string()
                } else {
                    format!("every {h} hours")
                }
            }
            Self::Every { minutes } => format!("every {minutes} minutes"),
            Self::Clock { times, days } => {
                let when = match days.as_slice() {
                    [] => "every day".to_string(),
                    [1, 2, 3, 4, 5] => "every weekday".to_string(),
                    [6, 7] => "every weekend".to_string(),
                    d => {
                        let names: Vec<&str> = d
                            .iter()
                            .map(|n| match n {
                                1 => "Mon",
                                2 => "Tue",
                                3 => "Wed",
                                4 => "Thu",
                                5 => "Fri",
                                6 => "Sat",
                                _ => "Sun",
                            })
                            .collect();
                        format!("every {}", names.join(", "))
                    }
                };
                format!("{when} at {}", times.join(" and "))
            }
        }
    }

    /// Planned times in `(after, upto]`, oldest first, for a clock rule. Only called with
    /// `after < upto`.
    fn clock_times(times: &[String], days: &[u8], tz: Tz, after: i64, upto: i64) -> Vec<i64> {
        let Some(end) = tz.timestamp_opt(upto, 0).single() else {
            return Vec::new();
        };
        let floor = upto - LOOKBACK_DAYS * 86_400;
        let start = tz
            .timestamp_opt(after.max(floor), 0)
            .single()
            .map_or(end.date_naive(), |t| t.date_naive())
            - Duration::days(1);
        let parsed: Vec<NaiveTime> = times.iter().filter_map(|t| parse_time(t).ok()).collect();
        let mut out = Vec::new();
        let mut date = start;
        while date <= end.date_naive() + Duration::days(1) {
            let day = u8::try_from(date.weekday().number_from_monday()).unwrap_or(0);
            if days.is_empty() || days.contains(&day) {
                for t in &parsed {
                    let at = resolve_wall_clock(tz, date.and_time(*t));
                    if at > after && at <= upto {
                        out.push(at);
                    }
                }
            }
            date += Duration::days(1);
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The overdue run at `now`. `anchor` is when the rule was made, edited or resumed and
    /// `last_planned` the newest planned time already claimed: only times after both count. Many
    /// overdue times fold into one run that names how many it stands for.
    pub fn due(&self, tz: Tz, anchor: i64, last_planned: Option<i64>, now: i64) -> Option<Due> {
        let base = anchor.max(last_planned.unwrap_or(i64::MIN));
        if now <= base {
            return None;
        }
        match self {
            Self::Every { minutes } => {
                let step = i64::from(*minutes) * 60;
                let newest = (now - anchor) / step;
                let seen = (base - anchor) / step;
                (newest > seen && newest >= 1).then(|| Due {
                    planned_at: anchor + newest * step,
                    folded: newest - seen - 1,
                })
            }
            Self::Clock { times, days } => {
                let all = Self::clock_times(times, days, tz, base, now);
                let planned_at = *all.last()?;
                Some(Due {
                    planned_at,
                    folded: all.len() as i64 - 1,
                })
            }
        }
    }

    /// The first planned time after `from`, for telling the owner when it runs next.
    pub fn next_after(&self, tz: Tz, anchor: i64, from: i64) -> Option<i64> {
        match self {
            Self::Every { minutes } => {
                let step = i64::from(*minutes) * 60;
                let k = ((from - anchor) / step).max(0) + 1;
                Some(anchor + k * step)
            }
            Self::Clock { times, days } => {
                let horizon = from + 8 * 86_400;
                Self::clock_times(times, days, tz, from, horizon)
                    .first()
                    .copied()
            }
        }
    }
}

/// The wall clock in `tz` for a planned time: `Mon 07:00`.
pub fn local_label(tz: Tz, epoch: i64) -> String {
    tz.timestamp_opt(epoch, 0)
        .single()
        .map_or_else(String::new, |t| {
            format!(
                "{} {:02}:{:02}",
                t.format("%a %-d %b"),
                t.hour(),
                t.minute()
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    const KLA: Tz = chrono_tz::Africa::Kampala;

    fn at(date: &str, time: &str) -> i64 {
        let d = NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
        resolve_wall_clock(
            KLA,
            d.and_time(NaiveTime::parse_from_str(time, "%H:%M").unwrap()),
        )
    }

    fn weekdays_7am() -> Schedule {
        Schedule::from_words(Some("07:00"), Some("weekdays"), None).unwrap()
    }

    #[test]
    fn words_become_a_rule_and_bad_ones_say_what_is_allowed() {
        assert_eq!(
            Schedule::from_words(Some("18:30, 7:00"), Some("mon,wed"), None).unwrap(),
            Schedule::Clock {
                times: vec!["07:00".into(), "18:30".into()],
                days: vec![1, 3]
            }
        );
        assert_eq!(parse_days("daily").unwrap(), Vec::<u8>::new());
        assert_eq!(parse_days("1,2,3,4,5,6,7").unwrap(), Vec::<u8>::new());
        assert!(
            Schedule::from_words(Some("7am"), None, None)
                .unwrap_err()
                .to_string()
                .contains("07:00")
        );
        assert!(Schedule::from_words(Some("07:00"), None, Some(30)).is_err());
        assert!(Schedule::from_words(None, None, None).is_err());
        assert!(Schedule::from_words(None, Some("mon"), Some(30)).is_err());
        assert!(
            Schedule::from_words(None, None, Some(5))
                .unwrap_err()
                .to_string()
                .contains("15")
        );
        assert_eq!(
            Schedule::from_words(None, None, Some(120))
                .unwrap()
                .describe(),
            "every 2 hours"
        );
        assert_eq!(weekdays_7am().describe(), "every weekday at 07:00");
        let again = Schedule::parse(&weekdays_7am().to_json()).unwrap();
        assert_eq!(again, weekdays_7am());
    }

    #[test]
    fn a_clock_rule_is_due_after_its_time_in_the_owners_zone_and_not_before() {
        let s = weekdays_7am();
        let anchor = at("2026-12-07", "06:00"); // a Monday
        assert_eq!(s.due(KLA, anchor, None, at("2026-12-07", "06:59")), None);
        let due = s.due(KLA, anchor, None, at("2026-12-07", "07:00")).unwrap();
        assert_eq!(
            due,
            Due {
                planned_at: at("2026-12-07", "07:00"),
                folded: 0
            }
        );
        // Once claimed, the same time is not due again.
        assert_eq!(
            s.due(KLA, anchor, Some(due.planned_at), at("2026-12-07", "09:00")),
            None
        );
    }

    #[test]
    fn a_rule_made_after_todays_time_waits_for_the_next_day() {
        let s = weekdays_7am();
        let anchor = at("2026-12-07", "08:00");
        assert_eq!(s.due(KLA, anchor, None, at("2026-12-07", "20:00")), None);
        assert_eq!(
            s.next_after(KLA, anchor, anchor),
            Some(at("2026-12-08", "07:00"))
        );
    }

    #[test]
    fn weekdays_skip_the_weekend_and_downtime_folds_into_one_run() {
        let s = weekdays_7am();
        let anchor = at("2026-12-03", "12:00"); // Thursday
        // Down from Thursday to Tuesday morning: Fri, Mon, Tue are overdue, Sat and Sun are not.
        let due = s.due(KLA, anchor, None, at("2026-12-08", "07:30")).unwrap();
        assert_eq!(due.planned_at, at("2026-12-08", "07:00"));
        assert_eq!(due.folded, 2);
        assert_eq!(
            s.next_after(KLA, anchor, at("2026-12-04", "08:00")),
            Some(at("2026-12-07", "07:00"))
        );
    }

    #[test]
    fn two_times_a_day_each_run_and_a_clock_going_back_changes_nothing() {
        let s = Schedule::from_words(Some("07:00,18:00"), None, None).unwrap();
        let anchor = at("2026-12-07", "00:00");
        let first = s.due(KLA, anchor, None, at("2026-12-07", "07:05")).unwrap();
        let second = s
            .due(
                KLA,
                anchor,
                Some(first.planned_at),
                at("2026-12-07", "18:05"),
            )
            .unwrap();
        assert_eq!(second.planned_at, at("2026-12-07", "18:00"));
        // The clock steps back an hour: what was claimed stays claimed.
        assert_eq!(
            s.due(
                KLA,
                anchor,
                Some(second.planned_at),
                at("2026-12-07", "17:05")
            ),
            None
        );
    }

    #[test]
    fn an_interval_rule_counts_from_its_anchor_and_folds() {
        let s = Schedule::from_words(None, None, Some(60)).unwrap();
        let anchor = 1_000_000;
        assert_eq!(s.due(KLA, anchor, None, anchor + 3599), None);
        assert_eq!(
            s.due(KLA, anchor, None, anchor + 3600),
            Some(Due {
                planned_at: anchor + 3600,
                folded: 0
            })
        );
        // Four hours later with nothing claimed since: one run, three folded.
        let d = s
            .due(KLA, anchor, Some(anchor + 3600), anchor + 5 * 3600 + 10)
            .unwrap();
        assert_eq!(
            d,
            Due {
                planned_at: anchor + 5 * 3600,
                folded: 3
            }
        );
        assert_eq!(s.next_after(KLA, anchor, anchor + 10), Some(anchor + 3600));
    }

    #[test]
    fn a_time_a_clock_change_skips_still_runs_once() {
        // Kampala has no clock change, so check a zone that does: 02:30 does not exist on
        // 2026-03-08 in New York and the run lands just after the gap.
        let ny = chrono_tz::America::New_York;
        let s = Schedule::from_words(Some("02:30"), None, None).unwrap();
        let d = NaiveDate::from_ymd_opt(2026, 3, 8).unwrap();
        let anchor = resolve_wall_clock(ny, d.and_time(NaiveTime::from_hms_opt(0, 0, 0).unwrap()));
        let now = anchor + 12 * 3600;
        let due = s.due(ny, anchor, None, now).unwrap();
        assert!(due.planned_at > anchor && due.planned_at <= now);
        assert_eq!(s.due(ny, anchor, Some(due.planned_at), now), None);
    }

    #[test]
    fn local_label_shows_the_owners_clock() {
        assert_eq!(
            local_label(KLA, at("2026-12-07", "07:00")),
            "Mon 7 Dec 07:00"
        );
    }
}
