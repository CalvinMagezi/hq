//! What a blocked task waits on, read from the words already on it: `waiting_on` and, for pull
//! requests, `blocked_reason`. Plain rules, no model. Only what can be checked is returned: a date,
//! other tasks, pull requests and the owner's computers. A person, a key or a decision is left to
//! the owner.

use chrono::NaiveDate;

use crate::merge_check::parse_pr_ref;

/// Words that mean "a computer of the owner's" without naming which.
const ANY_COMPUTER: [&str; 3] = ["laptop", "computer", "desktop"];
/// Most pull requests read for one task.
const MAX_PRS: usize = 3;

/// One thing a blocked task waits on that can be checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wait {
    /// The day has come.
    Date(NaiveDate),
    /// The task with this display id is complete.
    Task(String),
    /// This pull request has merged or closed.
    Pr { repo: String, number: u64 },
    /// This computer answers.
    Computer(String),
}

/// `ABC-12` or `AREA-PROJECT-007`: capitals and digits, then a number.
fn is_task_id(word: &str) -> bool {
    let Some((prefix, number)) = word.rsplit_once('-') else {
        return false;
    };
    !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
        && prefix.starts_with(|c: char| c.is_ascii_uppercase())
        && prefix
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
}

/// A date on its own, or after "until" or "after". A date inside a sentence is not a wait.
fn date(text: &str) -> Option<NaiveDate> {
    let text = text.to_lowercase();
    let text = text
        .strip_prefix("until ")
        .or_else(|| text.strip_prefix("after "))
        .unwrap_or(&text);
    NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").ok()
}

/// Task ids, when that is all the text holds.
fn tasks(text: &str) -> Vec<String> {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty() && !w.eq_ignore_ascii_case("and"))
        .collect();
    if words.iter().all(|w| is_task_id(w)) {
        words.into_iter().map(str::to_string).collect()
    } else {
        Vec::new()
    }
}

/// The computer the text names, when that is all it says. `computers` are the paired ones; "the
/// laptop" means one only when there is just one to mean.
fn computer(text: &str, computers: &[String]) -> Option<String> {
    let text = text.to_lowercase();
    let name = ["the ", "my "]
        .iter()
        .find_map(|p| text.strip_prefix(p))
        .unwrap_or(&text);
    if let Some(found) = computers.iter().find(|c| c.eq_ignore_ascii_case(name)) {
        return Some(found.clone());
    }
    match computers {
        [only] if ANY_COMPUTER.contains(&name) => Some(only.clone()),
        _ => None,
    }
}

fn pull_requests(text: &str, out: &mut Vec<Wait>) {
    for word in text.split(|c: char| c.is_whitespace() || c == ',') {
        let word = word
            .trim_start_matches(['(', '[', '<'])
            .trim_end_matches(['.', ':', ';', ')', ']', '>']);
        if let Some((repo, number)) = parse_pr_ref(word) {
            let found = Wait::Pr { repo, number };
            if !out.contains(&found) && out.len() < MAX_PRS {
                out.push(found);
            }
        }
    }
}

/// Everything checkable the task says it waits on. All of it has to happen.
pub fn waits(waiting_on: &str, blocked_reason: &str, computers: &[String]) -> Vec<Wait> {
    let on = waiting_on.trim();
    let mut out = Vec::new();
    if let Some(day) = date(on) {
        out.push(Wait::Date(day));
    } else if let Some(name) = computer(on, computers) {
        out.push(Wait::Computer(name));
    } else if !on.is_empty() {
        out.extend(tasks(on).into_iter().map(Wait::Task));
    }
    let mut prs = Vec::new();
    pull_requests(on, &mut prs);
    pull_requests(blocked_reason, &mut prs);
    out.extend(prs);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(repo: &str, number: u64) -> Wait {
        Wait::Pr {
            repo: repo.into(),
            number,
        }
    }

    #[test]
    fn only_what_can_be_checked_is_read() {
        let mac = vec!["mac".to_string()];
        let day = NaiveDate::from_ymd_opt(2027, 1, 5).unwrap();
        assert_eq!(waits("until 2027-01-05", "", &mac), [Wait::Date(day)]);
        assert_eq!(
            waits("WK-001 and AREA-APP-012", "", &mac),
            [
                Wait::Task("WK-001".into()),
                Wait::Task("AREA-APP-012".into())
            ]
        );
        for on in ["mac", "my laptop", "The computer", "MAC"] {
            assert_eq!(waits(on, "", &mac), [Wait::Computer("mac".into())], "{on}");
        }
        assert_eq!(
            waits(
                "owner",
                "Needs a yes to merge (https://github.com/acme/app/pull/12).",
                &mac
            ),
            [pr("acme/app", 12)]
        );
        assert_eq!(waits("acme/app#7", "", &mac), [pr("acme/app", 7)]);
        // A person, a sentence with a date in it, a task id among other words, a computer nobody
        // paired and no words at all: nothing to check.
        for (on, why) in [
            ("owner", "waiting for the API key"),
            ("Alex", "they are back on 2027-01-05"),
            ("review of WK-001 by Alex", ""),
            ("server", ""),
            ("", ""),
        ] {
            assert_eq!(waits(on, why, &mac), [], "{on} {why}");
        }
        let two = vec!["mac".to_string(), "box".to_string()];
        assert_eq!(waits("laptop", "", &two), [], "which one is not said");
        assert_eq!(waits("box", "", &two), [Wait::Computer("box".into())]);
    }
}
