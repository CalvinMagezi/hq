//! Reading a meeting's notes document (Gemini's export as markdown) by rules: the summary, the
//! decisions, and who was asked to do what. No model reads it, so a line in a document can never
//! steer HQ: at most it becomes a task the owner has not accepted.
//!
//! The export has parts the rules care about, each under a heading: `Summary`, `Decisions` (with
//! `Aligned` and `Needs Further Discussion` under it), `Next steps`, and `Transcript`, where
//! reading stops.

use std::sync::LazyLock;

use chrono::{Datelike, Duration, NaiveDate, Weekday};
use regex::Regex;

const LINE_CHARS: usize = 600;
const MAX_SUMMARY_LINES: usize = 12;
const MAX_DECISIONS: usize = 30;
const MAX_ACTIONS: usize = 30;
const MAX_INVITED: usize = 40;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MeetingNotes {
    pub summary: Vec<String>,
    /// Only what the meeting agreed on.
    pub decisions: Vec<String>,
    pub actions: Vec<Action>,
    pub invited: Vec<String>,
}

impl MeetingNotes {
    /// Nothing to file yet: the notes are still being written.
    pub fn is_empty(&self) -> bool {
        self.summary.is_empty() && self.decisions.is_empty() && self.actions.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    /// The names it is given to, as written. Empty when it names nobody.
    pub owners: Vec<String>,
    pub text: String,
}

/// The meeting's name and day from the document's name,
/// `<meeting> - YYYY/MM/DD HH:MM TZ - Notes by Gemini`.
pub fn doc_name(name: &str) -> Option<(String, NaiveDate)> {
    static NAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^(.*?)\s*[-–]\s*(\d{4})/(\d{2})/(\d{2})(?:\s+\d{1,2}:\d{2}[^-–]*)?\s*[-–]\s*Notes by Gemini\s*$",
        )
        .expect("document name")
    });
    let found = NAME.captures(name.trim())?;
    let part = |i: usize| found[i].parse::<u32>().ok();
    let date = NaiveDate::from_ymd_opt(i32::try_from(part(2)?).ok()?, part(3)?, part(4)?)?;
    let title = found[1].trim().to_string();
    (!title.is_empty()).then_some((title, date))
}

/// A line without markdown's emphasis, escapes and link targets.
fn plain(line: &str) -> String {
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[([^\]\\]*)\]\([^)]*\)").expect("markdown link"));
    let line = LINK.replace_all(line, "$1");
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek().is_some_and(char::is_ascii_punctuation) => {}
            '*' if chars.peek() == Some(&'*') => {
                chars.next();
            }
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(LINE_CHARS)
        .collect()
}

fn bullet(line: &str) -> Option<&str> {
    static BULLET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*(?:[-*+•]|\d{1,2}[.)])\s+(?:\\?\[[ xX]?\\?\]\s+)?(.*)$").expect("bullet")
    });
    BULLET
        .captures(line)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Other,
    Summary,
    /// Under `Decisions`; the flag says whether these were agreed.
    Decisions(bool),
    Actions,
}

/// The part a heading starts, given the part it is in. `None` at the transcript.
fn part_of(heading: &str, current: Part) -> Option<Part> {
    let name = plain(heading)
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim_end_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    Some(match name.as_str() {
        n if n.starts_with("transcript") => return None,
        "summary" => Part::Summary,
        "decisions" => Part::Decisions(true),
        "next steps" | "suggested next steps" | "action items" => Part::Actions,
        "aligned" if matches!(current, Part::Decisions(_)) => Part::Decisions(true),
        _ if matches!(current, Part::Decisions(_))
            && matches!(
                name.as_str(),
                "needs further discussion" | "disagreed" | "shelved" | "open"
            ) =>
        {
            Part::Decisions(false)
        }
        _ => Part::Other,
    })
}

/// `[Ada Lovelace] Send the plan`, or `Ada Lovelace will send the plan` (`Ada will` too).
fn action(text: &str, known: &[String]) -> Action {
    let text = plain(text);
    if let Some(rest) = text.strip_prefix('[')
        && let Some((who, what)) = rest.split_once(']')
        && who.chars().count() <= 120
    {
        let owners = who
            .replace(" and ", ",")
            .replace('&', ",")
            .split(',')
            .map(|o| o.trim().to_string())
            .filter(|o| !o.is_empty())
            .collect();
        return Action {
            owners,
            text: what.trim().to_string(),
        };
    }
    let lower = text.to_lowercase();
    let owners = known
        .iter()
        .filter(|name| {
            let name = name.to_lowercase();
            let first = name.split_whitespace().next().unwrap_or_default();
            [name.as_str(), first]
                .iter()
                .any(|n| !n.is_empty() && lower.starts_with(&format!("{n} will ")))
        })
        .take(1)
        .cloned()
        .collect();
    Action { owners, text }
}

/// Reads the document. `names` are the owner's names, to know a sentence that starts with one.
pub fn parse(markdown: &str, names: &[String]) -> MeetingNotes {
    let mut out = MeetingNotes::default();
    let mut part = Part::Other;
    // The first list of next steps is the one; later ones repeat it.
    let mut actions_done = false;
    let mut summary_done = false;
    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            actions_done |= part == Part::Actions && !out.actions.is_empty();
            summary_done |= part == Part::Summary && !out.summary.is_empty();
            match part_of(trimmed.trim_start_matches('#'), part) {
                Some(next) => part = next,
                None => break,
            }
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        if out.invited.is_empty()
            && let Some(rest) = plain(trimmed).strip_prefix("Invited ")
        {
            out.invited = names_in(trimmed).unwrap_or_else(|| {
                rest.split(',')
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty() && !n.contains('@'))
                    .take(MAX_INVITED)
                    .collect()
            });
            continue;
        }
        match part {
            Part::Summary if !summary_done && out.summary.len() < MAX_SUMMARY_LINES => {
                let text = plain(bullet(line).unwrap_or(trimmed));
                if !text.is_empty() {
                    out.summary.push(text);
                }
            }
            Part::Decisions(true) if out.decisions.len() < MAX_DECISIONS => {
                if let Some(text) = bullet(line).map(plain).filter(|t| !t.is_empty()) {
                    out.decisions.push(text);
                }
            }
            Part::Actions if !actions_done && out.actions.len() < MAX_ACTIONS => {
                if let Some(text) = bullet(line) {
                    let a = action(text, names);
                    if !a.text.is_empty() && !out.actions.contains(&a) {
                        out.actions.push(a);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The names of the links on an `Invited` line, never the addresses.
fn names_in(line: &str) -> Option<Vec<String>> {
    static NAMED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[([^\]\\@]+)\]\(mailto:[^)]*\)").expect("invited name"));
    let names: Vec<String> = NAMED
        .captures_iter(line)
        .map(|c| plain(&c[1]))
        .take(MAX_INVITED)
        .collect();
    (!names.is_empty()).then_some(names)
}

/// Whether an action given to `owners` is the owner's, who is called one of `names`.
pub fn is_owners(owners: &[String], names: &[String]) -> bool {
    owners.iter().any(|owner| {
        let owner = owner.trim().to_lowercase();
        names.iter().any(|name| {
            let name = name.trim().to_lowercase();
            !name.is_empty()
                && (owner == name || name.split_whitespace().next() == Some(owner.as_str()))
        })
    })
}

/// When an action is wanted, only as its own words say.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct When {
    pub due: Option<NaiveDate>,
    /// For "next week" with no day: when to start looking, not a deadline.
    pub start: Option<NaiveDate>,
}

fn weekday(word: &str) -> Option<Weekday> {
    word.parse().ok()
}

fn month(word: &str) -> Option<u32> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let head = word.get(..3)?.to_lowercase();
    MONTHS
        .iter()
        .position(|m| *m == head)
        .and_then(|i| u32::try_from(i + 1).ok())
}

/// The Monday of the week after `day`'s.
fn next_monday(day: NaiveDate) -> NaiveDate {
    day + Duration::days(7 - i64::from(day.weekday().num_days_from_monday()))
}

/// The first `weekday` after `day`.
fn coming(day: NaiveDate, wanted: Weekday) -> NaiveDate {
    let ahead = (7 + wanted.num_days_from_monday() - day.weekday().num_days_from_monday()) % 7;
    day + Duration::days(i64::from(if ahead == 0 { 7 } else { ahead }))
}

/// A day of a month named in a meeting held on `meeting`: this year, or next when that would be
/// well in the past.
fn dated(meeting: NaiveDate, month: u32, day: u32) -> Option<NaiveDate> {
    let this = NaiveDate::from_ymd_opt(meeting.year(), month, day)?;
    if meeting - this > Duration::days(60) {
        NaiveDate::from_ymd_opt(meeting.year() + 1, month, day)
    } else {
        Some(this)
    }
}

/// Reads "by Wednesday of next week", "by end of day Friday", "before December 18", "by 5pm
/// tomorrow" and the like. A date needs a word that makes it a deadline; anything unclear gives no date.
pub fn when(text: &str, meeting: NaiveDate) -> When {
    static DEADLINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?ix)\b(?:by|before|due(?:\s+on|\s+by)?|no\s+later\s+than|deadline(?:\s+of|\s+is)?)\s+
            (?:the\s+)?
            (?:(?:end\s+of\s+(?:the\s+)?day|end\s+of|eod|cob|close\s+of\s+business
                 |noon|\d{1,2}(?::\d{2}|(?::\d{2})?\s*[ap]\.?m\.?))\s+(?:on\s+)?)?
            (?:
                (?P<iso>\d{4}-\d{2}-\d{2})
              | (?P<today>today|(?:end\s+of\s+(?:the\s+)?day|eod|cob|close\s+of\s+business)\b)
              | (?P<tomorrow>tomorrow)
              | (?P<wd>monday|tuesday|wednesday|thursday|friday|saturday|sunday)
                    (?P<nw>\s+(?:of\s+)?next\s+week)?
              | next\s+week\s+on\s+(?P<wd2>monday|tuesday|wednesday|thursday|friday|saturday|sunday)
              | (?P<m1>jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.?\s+(?P<d1>\d{1,2})(?:st|nd|rd|th)?\b
              | (?P<d2>\d{1,2})(?:st|nd|rd|th)?\s+(?:of\s+)?(?P<m2>jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\b
            )",
        )
        .expect("deadline words")
    });
    static NEXT_WEEK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\bnext\s+week\b").expect("next week"));
    let due = DEADLINE.captures(text).and_then(|c| {
        if let Some(iso) = c.name("iso") {
            return NaiveDate::parse_from_str(iso.as_str(), "%Y-%m-%d").ok();
        }
        if c.name("today").is_some() {
            return Some(meeting);
        }
        if c.name("tomorrow").is_some() {
            return meeting.succ_opt();
        }
        if let Some(day) = c.name("wd").and_then(|m| weekday(m.as_str())) {
            return Some(if c.name("nw").is_some() {
                next_monday(meeting) + Duration::days(i64::from(day.num_days_from_monday()))
            } else {
                coming(meeting, day)
            });
        }
        if let Some(day) = c.name("wd2").and_then(|m| weekday(m.as_str())) {
            return Some(
                next_monday(meeting) + Duration::days(i64::from(day.num_days_from_monday())),
            );
        }
        let (m, d) = match (c.name("m1"), c.name("d1"), c.name("m2"), c.name("d2")) {
            (Some(m), Some(d), _, _) | (_, _, Some(m), Some(d)) => (m.as_str(), d.as_str()),
            _ => return None,
        };
        dated(meeting, month(m)?, d.parse().ok()?)
    });
    let start = (due.is_none() && NEXT_WEEK.is_match(text)).then(|| next_monday(meeting));
    When { due, start }
}

/// The first sentence of `text`. The stop after an initial or a person's title ends nothing.
fn first_sentence(text: &str) -> &str {
    const TITLES: [&str; 8] = ["mr", "mrs", "ms", "dr", "prof", "st", "no", "vs"];
    text.match_indices(". ")
        .map(|(at, _)| &text[..at])
        .find(|head| {
            let word = head.rsplit([' ', '.']).next().unwrap_or_default();
            let initial = word.chars().count() == 1 && word.chars().all(char::is_uppercase);
            !initial && !TITLES.contains(&word.to_lowercase().as_str())
        })
        .unwrap_or(text)
        .trim_end_matches('.')
}

/// A short task title: the label before the first colon, else the first sentence.
pub fn task_title(text: &str) -> String {
    const MAX: usize = 90;
    // A label's colon has a space after it; the one in "10:30" or a link does not.
    let label = text
        .split_once(": ")
        .map(|(label, _)| label.trim())
        .filter(|l| l.chars().count() >= 4 && l.chars().count() <= MAX);
    let title = label.unwrap_or_else(|| first_sentence(text));
    if title.chars().count() <= MAX {
        return title.to_string();
    }
    let cut: String = title.chars().take(MAX).collect();
    format!(
        "{}…",
        cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head)
    )
}

#[cfg(test)]
mod tests;
