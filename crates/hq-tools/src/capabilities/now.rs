//! "Now": what HQ could say to the owner while the chat is idle, built from what is actually
//! pending: tasks due or overdue, things waiting on the owner, a topic that went quiet with work
//! still open, and what an older chat left open.
//! Pure and on the device: no model, no network. It is a ranker over a snapshot
//! ([`Signals`]) and what the person did with earlier suggestions
//! ([`hq_db::now_suggestions::Blocked`]), so every rule here is a plain test.
//!
//! Quiet is the default. At most [`MAX`] suggestions, none when nothing is pending, none at
//! night, and anything the person tapped, dismissed or ignored stays away for a while
//! (`hq_db::now_suggestions`). A suggestion never changes anything by itself: a tap sends the
//! request in `prompt` as the owner's own message, and everything that follows is the normal chat.
//!
//! Adoption data (`docs/security/ADOPTION_DATA.md`): the rows behind the feedback hold keys and
//! kinds only, and none of this reaches a model except the request the owner chooses to send.

use std::collections::HashSet;

use chrono::{Datelike, NaiveDate};
use hq_db::now_suggestions::Blocked;
use serde::Serialize;

/// Most suggestions at once.
pub const MAX: usize = 2;
/// First and last local hour (the last exclusive) in which anything is suggested.
const AWAKE: std::ops::Range<u32> = 6..22;
/// From this hour, what is due tomorrow comes up too, so the evening is for getting ready.
const EVENING_HOUR: u32 = 17;
/// A matter younger than this is probably still being handled in the chat it came from.
const MATTER_MIN_AGE_DAYS: i64 = 1;
/// A matter older than this is more likely stale than open.
const MATTER_MAX_AGE_DAYS: i64 = 30;
/// A pill is read at a glance.
pub const LABEL_MAX: usize = 40;

pub const KIND_DUE: &str = "now_due";
pub const KIND_WAITING: &str = "now_waiting";
pub const KIND_MATTER: &str = "now_matter";
pub const KIND_BACKUP: &str = "now_backup";
pub const KIND_TOPIC: &str = "now_topic";
pub const KIND_HELPER: &str = "now_helper";
pub const KIND_REVIEW: &str = "now_review";
/// Every kind a suggestion can have, for the routes that take one.
pub const KINDS: [&str; 7] = [
    KIND_DUE,
    KIND_WAITING,
    KIND_MATTER,
    KIND_BACKUP,
    KIND_TOPIC,
    KIND_HELPER,
    KIND_REVIEW,
];
/// Fewest tasks waiting for review before the queue is worth a card of its own.
pub const REVIEW_MIN: i64 = 5;
/// The key of a topic suggestion starts with this, then the topic's id.
pub const TOPIC_KEY_PREFIX: &str = "topic:";

/// How a report or Settings names a kind of suggestion, in the person's words.
pub fn kind_says(kind: &str) -> Option<&'static str> {
    match kind {
        KIND_DUE => Some("Tell you what is due or overdue"),
        KIND_WAITING => Some("Tell you what waits on you"),
        KIND_MATTER => Some("Bring back what an older chat left open"),
        KIND_BACKUP => Some("Tell you when there is no recent backup"),
        KIND_TOPIC => Some("Bring back a topic that went quiet with work still open"),
        KIND_HELPER => Some("Tell you when a helper finished and nobody has decided on it"),
        KIND_REVIEW => Some("Tell you when many tasks are waiting for review"),
        _ => None,
    }
}

/// A task due soon, as the ranker sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    pub id: String,
    pub title: String,
    pub due: NaiveDate,
}

/// A task waiting on the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub id: String,
    pub title: String,
}

/// A helper that finished and is waiting for a decision (`hq_db::harness_sessions_registry::settle`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishedHelper {
    pub id: String,
    pub label: String,
    /// What the helper said it did, one bounded line. Its own words: shown to the owner on a long
    /// press, never put into the request a tap sends.
    pub summary: Option<String>,
}

/// A topic that went quiet with something still open (`hq_db::topics::quiet`). The caller passes
/// only topics whose name a model may be shown (`hq_db::topics::trust`), because a tap sends the
/// name back in the owner's own message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuietTopic {
    pub id: String,
    pub name: String,
    pub quiet_days: i64,
    /// Where the topic stands, from its running summary: only the owner's own words went into it
    /// and it still matches the topic's messages. Shown on a long press, never sent anywhere.
    pub line: Option<String>,
}

/// Something the owner asked for in an older chat that was neither done nor dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matter {
    pub text: String,
    /// The `m:` ref of the message that asked, which keeps the suggestion's identity stable.
    pub message_ref: Option<String>,
    /// The day the summary that listed it ends, `YYYY-MM-DD`.
    pub as_of: String,
}

/// There is no backup, or the newest is stale (`hq_backup::health`). Plain words, decided by the
/// caller, so this module needs nothing from the backup crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupGap {
    /// What the pill says, at most [`LABEL_MAX`] characters.
    pub label: String,
    /// The full sentence, for a long press.
    pub said: String,
}

/// Tasks waiting for review, from the task table alone (`hq_db::tasks::review_queue`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewQueue {
    /// Every task in review, whoever it is assigned to.
    pub waiting: i64,
    /// Of those, how many the newest live sweep plan found would pass on the facts alone. `None`
    /// when no sweep has been planned.
    pub would_pass: Option<i64>,
}

/// What is going on right now, in the owner's own clock.
#[derive(Debug, Clone)]
pub struct Signals {
    pub hour: u32,
    pub today: NaiveDate,
    pub due: Vec<Due>,
    pub waiting: Vec<Waiting>,
    /// Helpers that finished with nobody having decided on them, newest first.
    pub helpers: Vec<FinishedHelper>,
    /// Most recently active first.
    pub topics: Vec<QuietTopic>,
    pub matters: Vec<Matter>,
    /// Set only while there is no recent backup.
    pub backup: Option<BackupGap>,
    /// The review queue, when it has been read.
    pub review: Option<ReviewQueue>,
}

/// One suggestion, as the apps draw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Suggestion {
    /// Identity for feedback: the same thing keeps the same key from day to day.
    pub key: String,
    pub kind: &'static str,
    /// What the pill says, at most [`LABEL_MAX`] characters.
    pub label: String,
    /// The request a tap sends, in the owner's voice.
    pub prompt: String,
    /// Why it is here, in a few words, for a long press.
    pub why: String,
}

/// `text` cut to `max` characters at a word end where one is near, with an ellipsis.
pub fn cap(text: &str, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= max {
        return text;
    }
    let room: String = text.chars().take(max - 1).collect();
    let cut = room
        .rfind(' ')
        .filter(|at| *at >= max / 2)
        .map_or(room.as_str(), |at| &room[..at]);
    format!("{}…", cut.trim_end_matches([' ', ',', '.', ';', ':', '-']))
}

fn words(s: &str) -> HashSet<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2)
        .map(str::to_lowercase)
        .collect()
}

/// Whether two lines are about the same thing: at least half of the shorter one's words are in
/// the other, with at least two words to go on.
fn same_thing(a: &str, b: &str) -> bool {
    let (wa, wb) = (words(a), words(b));
    let (small, large) = if wa.len() <= wb.len() {
        (&wa, &wb)
    } else {
        (&wb, &wa)
    };
    small.len() >= 2 && small.intersection(large).count() * 2 >= small.len()
}

fn when_words(due: NaiveDate, today: NaiveDate) -> String {
    match (due - today).num_days() {
        0 => "due today".to_string(),
        1 => "due tomorrow".to_string(),
        n if n < 0 => format!("overdue since {}", due.format("%a %-d %b")),
        _ => format!("due {}", due.format("%a %-d %b")),
    }
}

fn due_suggestion(s: &Signals) -> Option<Suggestion> {
    // Tomorrow's tasks come up only in the evening; today's and overdue ones always do.
    let cutoff = if s.hour >= EVENING_HOUR {
        s.today.succ_opt().unwrap_or(s.today)
    } else {
        s.today
    };
    let mut open: Vec<&Due> = s.due.iter().filter(|d| d.due <= cutoff).collect();
    open.sort_by(|a, b| a.due.cmp(&b.due).then_with(|| a.id.cmp(&b.id)));
    let top = *open.first()?;
    let overdue = top.due < s.today;
    if open.len() == 1 {
        let lead = if overdue {
            "Overdue"
        } else if top.due == s.today {
            "Due today"
        } else {
            "Tomorrow"
        };
        return Some(Suggestion {
            key: format!("due:{}", top.id),
            kind: KIND_DUE,
            label: cap(&format!("{lead}: {}", top.title), LABEL_MAX),
            prompt: format!(
                "\"{}\" is {}. Help me finish it, and tell me what is in the way.",
                top.title,
                when_words(top.due, s.today)
            ),
            why: format!("A task of yours is {}", when_words(top.due, s.today)),
        });
    }
    let n = open.len();
    let label = if overdue {
        format!("{n} tasks due or overdue")
    } else if s.hour >= EVENING_HOUR && open.iter().any(|d| d.due > s.today) {
        format!("{n} tasks due by tomorrow")
    } else {
        format!("{n} tasks due today")
    };
    Some(Suggestion {
        key: format!("due:{}", top.id),
        kind: KIND_DUE,
        label,
        prompt: "What is due or overdue for me? Put them in the order I should do them and say what to start with."
            .to_string(),
        why: format!("{n} of your tasks are due soon"),
    })
}

fn waiting_suggestion(s: &Signals) -> Option<Suggestion> {
    let top = s.waiting.first()?;
    if s.waiting.len() == 1 {
        return Some(Suggestion {
            key: format!("waiting:{}", top.id),
            kind: KIND_WAITING,
            label: cap(&format!("Waiting on you: {}", top.title), LABEL_MAX),
            prompt: format!(
                "\"{}\" is waiting on me. Show me what it needs from me.",
                top.title
            ),
            why: "A task is waiting for your decision".to_string(),
        });
    }
    let n = s.waiting.len();
    Some(Suggestion {
        key: format!("waiting:{}", top.id),
        kind: KIND_WAITING,
        label: format!("{n} things wait on you"),
        prompt: "What is waiting on me? Go through it with me, one at a time.".to_string(),
        why: format!("{n} tasks are waiting for your decision"),
    })
}

/// A helper that finished and was not settled. The request names the session by its id and never
/// by its label or its own report: those are the helper's words, and a tap sends this text as the
/// owner's own message.
fn helper_suggestion(s: &Signals) -> Option<Suggestion> {
    let top = s.helpers.first()?;
    if s.helpers.len() == 1 {
        return Some(Suggestion {
            key: format!("helper:{}", top.id),
            kind: KIND_HELPER,
            label: cap(&format!("Helper done: {}", top.label), LABEL_MAX),
            prompt: format!(
                "The helper session {} has finished. Tell me what it did and what it left, and \
                 whether to keep it, use its result or close it.",
                top.id
            ),
            why: match &top.summary {
                Some(said) => format!("Finished: {}", cap(said, 160)),
                None => "A helper finished and nobody has decided on it".to_string(),
            },
        });
    }
    let n = s.helpers.len();
    Some(Suggestion {
        key: format!("helper:{}", top.id),
        kind: KIND_HELPER,
        label: format!("{n} helpers finished"),
        prompt: "Some helpers have finished. Go through them with me: what each one did, and \
                 whether to keep it, use its result or close it."
            .to_string(),
        why: format!("{n} helpers finished and nobody has decided on them"),
    })
}

/// One a week at most: the key names the ISO week, so a dismissal or a few days of being ignored
/// (`hq_db::now_suggestions`) keep it away until the next week, and it is not a task or a chat's
/// matter, so it comes after what is due and what waits.
fn backup_suggestion(s: &Signals) -> Option<Suggestion> {
    let gap = s.backup.as_ref()?;
    let week = s.today.iso_week();
    Some(Suggestion {
        key: format!("backup:{}-W{:02}", week.year(), week.week()),
        kind: KIND_BACKUP,
        label: cap(&gap.label, LABEL_MAX),
        prompt: "I have no recent backup of HQ. Walk me through setting one up: where it should \
                 go, where the key is kept, and what you need from me. Do not turn anything on \
                 until I say."
            .to_string(),
        why: gap.said.clone(),
    })
}

/// The review queue as one card: how many wait and, when a plan exists, how many would pass on the
/// facts alone. Task facts only: no model, nothing read from a task's text. One key a week
/// (`review:<ISO week>`), so a dismissal or being ignored keeps it away until the next week. A tap
/// asks HQ to go through the queue and moves nothing.
fn review_suggestion(s: &Signals) -> Option<Suggestion> {
    let q = s.review.as_ref().filter(|q| q.waiting >= REVIEW_MIN)?;
    let week = s.today.iso_week();
    let (label, why) = match q.would_pass {
        Some(m) if m > 0 => (
            format!("{} to review, {m} would pass", q.waiting),
            format!(
                "{} tasks wait for review; {m} of them would pass on the facts alone",
                q.waiting
            ),
        ),
        _ => (
            format!("{} tasks wait for review", q.waiting),
            format!(
                "{} tasks are in review and nobody has looked at them",
                q.waiting
            ),
        ),
    };
    Some(Suggestion {
        key: format!("review:{}-W{:02}", week.year(), week.week()),
        kind: KIND_REVIEW,
        label: cap(&label, LABEL_MAX),
        prompt: "Many tasks are waiting for review. Go through the queue with me: start with the \
                 ones that would pass on the facts alone, then what is stuck and why. Do not \
                 change anything until I say."
            .to_string(),
        why,
    })
}

/// One topic, the most recently active that is not already said by a task suggestion. The key is
/// the topic's id, so a dismissal keeps that topic away and the next quiet one can come up.
fn topic_suggestion(
    s: &Signals,
    taken: &[String],
    allowed: &dyn Fn(&Suggestion) -> bool,
) -> Option<Suggestion> {
    s.topics.iter().find_map(|t| {
        if taken.iter().any(|x| same_thing(x, &t.name)) {
            return None;
        }
        let name = cap(&t.name, 60);
        let suggestion = Suggestion {
            key: format!("{TOPIC_KEY_PREFIX}{}", t.id),
            kind: KIND_TOPIC,
            label: cap(&format!("Pick up: {name}"), LABEL_MAX),
            prompt: format!(
                "Let's pick up \"{name}\" again. It has been quiet for {} days. Where did we leave \
                 it, and what is the next step?",
                t.quiet_days
            ),
            why: match &t.line {
                Some(line) => format!("Quiet for {} days. {}", t.quiet_days, cap(line, 160)),
                None => format!("Quiet for {} days, with work still open", t.quiet_days),
            },
        };
        allowed(&suggestion).then_some(suggestion)
    })
}

fn age_days(as_of: &str, today: NaiveDate) -> Option<i64> {
    NaiveDate::parse_from_str(as_of, "%Y-%m-%d")
        .ok()
        .map(|d| (today - d).num_days())
}

fn matter_suggestion(
    s: &Signals,
    taken: &[String],
    allowed: &dyn Fn(&Suggestion) -> bool,
) -> Option<Suggestion> {
    s.matters.iter().find_map(|m| {
        let age = age_days(&m.as_of, s.today)?;
        if !(MATTER_MIN_AGE_DAYS..=MATTER_MAX_AGE_DAYS).contains(&age) {
            return None;
        }
        // Already said by a task suggestion: do not say it twice.
        if taken.iter().any(|t| same_thing(t, &m.text)) {
            return None;
        }
        let suggestion = Suggestion {
            key: hq_db::now_suggestions::matter_key(m.message_ref.as_deref(), &m.text),
            kind: KIND_MATTER,
            label: cap(&format!("Pick up: {}", m.text), LABEL_MAX),
            prompt: format!(
                "Let's pick this up again: {}. Where did we leave it?",
                m.text
            ),
            why: format!("Left open in a chat, as of {}", m.as_of),
        };
        // One that was dismissed or finished gives way to the next open matter.
        allowed(&suggestion).then_some(suggestion)
    })
}

/// The suggestions for right now, best first, at most [`MAX`]: due tasks, then what waits on the
/// owner, then a finished helper nobody decided on, then no recent backup, then a long review queue, then one quiet topic, then one open matter. A person's past answers (`blocked`) and the types they hid
/// (`muted`) are honoured; nothing is returned at night or when nothing is pending.
pub fn rank(s: &Signals, blocked: &Blocked, muted: &HashSet<String>) -> Vec<Suggestion> {
    if !AWAKE.contains(&s.hour) {
        return Vec::new();
    }
    let allowed = |x: &Suggestion| {
        !blocked.keys.contains(&x.key) && !blocked.kinds.contains(x.kind) && !muted.contains(x.kind)
    };
    let mut out: Vec<Suggestion> = Vec::new();
    let mut taken: Vec<String> = s.due.iter().map(|d| d.title.clone()).collect();
    taken.extend(s.waiting.iter().map(|w| w.title.clone()));
    for found in [
        due_suggestion(s),
        waiting_suggestion(s),
        helper_suggestion(s),
        backup_suggestion(s),
        review_suggestion(s),
    ]
    .into_iter()
    .flatten()
    {
        if allowed(&found) {
            out.push(found);
        }
    }
    if let Some(t) = topic_suggestion(s, &taken, &allowed) {
        taken.push(t.label.clone());
        out.push(t);
    }
    if let Some(m) = matter_suggestion(s, &taken, &allowed) {
        out.push(m);
    }
    out.truncate(MAX);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn signals() -> Signals {
        Signals {
            hour: 9,
            today: day("2026-12-03"),
            due: vec![],
            waiting: vec![],
            helpers: vec![],
            topics: vec![],
            matters: vec![],
            backup: None,
            review: None,
        }
    }

    fn due(id: &str, title: &str, d: &str) -> Due {
        Due {
            id: id.into(),
            title: title.into(),
            due: day(d),
        }
    }

    fn none() -> (Blocked, HashSet<String>) {
        (Blocked::default(), HashSet::new())
    }

    fn rank_plain(s: &Signals) -> Vec<Suggestion> {
        let (b, m) = none();
        rank(s, &b, &m)
    }

    #[test]
    fn nothing_pending_says_nothing() {
        assert!(rank_plain(&signals()).is_empty());
    }

    fn gap() -> BackupGap {
        BackupGap {
            label: "Last backup 5 days ago".into(),
            said: "The last backup was 5 days ago.".into(),
        }
    }

    #[test]
    fn no_recent_backup_comes_up_once_with_the_week_in_its_key() {
        let mut s = signals();
        s.backup = Some(gap());
        let out = rank_plain(&s);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, KIND_BACKUP);
        assert_eq!(out[0].key, "backup:2026-W49");
        assert_eq!(out[0].label, "Last backup 5 days ago");
        assert!(out[0].prompt.contains("Do not turn anything on"));
        // The next week is a new suggestion; the same week keeps one key.
        s.today = day("2026-12-10");
        assert_eq!(rank_plain(&s)[0].key, "backup:2026-W50");
    }

    #[test]
    fn a_backup_gap_gives_way_to_due_tasks_and_waiting_ones_and_can_be_dismissed() {
        let mut s = signals();
        s.backup = Some(gap());
        s.due.push(due("t1", "Pay rent", "2026-12-03"));
        s.waiting.push(Waiting {
            id: "w1".into(),
            title: "Approve the plan".into(),
        });
        let kinds: Vec<_> = rank_plain(&s).iter().map(|x| x.kind).collect();
        assert_eq!(kinds, [KIND_DUE, KIND_WAITING], "two is the most");
        s.due.clear();
        s.waiting.clear();
        let mut blocked = Blocked::default();
        blocked.keys.insert("backup:2026-W49".into());
        assert!(rank(&s, &blocked, &HashSet::new()).is_empty());
        let muted = HashSet::from([KIND_BACKUP.to_string()]);
        assert!(rank(&s, &Blocked::default(), &muted).is_empty());
    }

    fn quiet(id: &str, name: &str, days: i64) -> QuietTopic {
        QuietTopic {
            id: id.into(),
            name: name.into(),
            quiet_days: days,
            line: None,
        }
    }

    #[test]
    fn a_quiet_topic_is_offered_by_name_with_its_id_as_the_key() {
        let mut s = signals();
        s.topics.push(quiet("tp1", "Website fees page", 4));
        let got = rank_plain(&s);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].kind, KIND_TOPIC);
        assert_eq!(got[0].key, "topic:tp1");
        assert_eq!(got[0].label, "Pick up: Website fees page");
        assert!(got[0].prompt.contains("\"Website fees page\""));
        assert!(got[0].prompt.contains("quiet for 4 days"));
        assert_eq!(got[0].why, "Quiet for 4 days, with work still open");
    }

    #[test]
    fn a_long_topic_name_is_cut_for_the_pill_and_the_request() {
        let mut s = signals();
        let name = "word ".repeat(40);
        s.topics.push(quiet("tp1", &name, 3));
        let got = rank_plain(&s);
        assert!(got[0].label.chars().count() <= LABEL_MAX);
        assert!(got[0].prompt.chars().count() < 200, "{}", got[0].prompt);
    }

    #[test]
    fn a_quiet_topic_gives_way_to_due_tasks_but_comes_before_an_open_matter() {
        let mut s = signals();
        s.topics.push(quiet("tp1", "Website fees page", 4));
        s.matters.push(Matter {
            text: "call the printer about flyers".into(),
            message_ref: Some("m:1".into()),
            as_of: "2026-12-01".into(),
        });
        let kinds: Vec<_> = rank_plain(&s).iter().map(|x| x.kind).collect();
        assert_eq!(kinds, [KIND_TOPIC, KIND_MATTER]);
        s.due.push(due("t1", "Pay rent", "2026-12-03"));
        s.waiting.push(Waiting {
            id: "w1".into(),
            title: "Approve the plan".into(),
        });
        let kinds: Vec<_> = rank_plain(&s).iter().map(|x| x.kind).collect();
        assert_eq!(kinds, [KIND_DUE, KIND_WAITING], "two is the most");
    }

    #[test]
    fn a_topic_already_said_by_a_task_or_by_the_matter_it_is_about_is_not_said_twice() {
        let mut s = signals();
        s.topics.push(quiet("tp1", "Website fees page", 4));
        s.due
            .push(due("t1", "Update website fees page", "2026-12-03"));
        assert_eq!(rank_plain(&s)[0].kind, KIND_DUE);
        assert_eq!(rank_plain(&s).len(), 1);
        // An open matter that is the same thing as the topic just offered is dropped.
        let mut s = signals();
        s.topics.push(quiet("tp1", "Website fees page", 4));
        s.matters.push(Matter {
            text: "fix the website fees page".into(),
            message_ref: Some("m:1".into()),
            as_of: "2026-12-01".into(),
        });
        let kinds: Vec<_> = rank_plain(&s).iter().map(|x| x.kind).collect();
        assert_eq!(kinds, [KIND_TOPIC]);
    }

    #[test]
    fn a_dismissed_topic_gives_way_to_the_next_and_a_muted_kind_says_nothing() {
        let mut s = signals();
        s.topics.push(quiet("tp1", "Website fees page", 4));
        s.topics.push(quiet("tp2", "Shop till float", 9));
        let mut blocked = Blocked::default();
        blocked.keys.insert("topic:tp1".into());
        let got = rank(&s, &blocked, &HashSet::new());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].key, "topic:tp2");
        let muted = HashSet::from([KIND_TOPIC.to_string()]);
        assert!(rank(&s, &Blocked::default(), &muted).is_empty());
    }

    fn helper(id: &str, label: &str, said: Option<&str>) -> FinishedHelper {
        FinishedHelper {
            id: id.into(),
            label: label.into(),
            summary: said.map(str::to_string),
        }
    }

    #[test]
    fn a_finished_helper_is_named_in_the_pill_and_its_report_is_only_for_the_long_press() {
        let mut s = signals();
        s.helpers.push(helper(
            "hs-1",
            "critique the plan",
            Some("Read the plan; two gaps."),
        ));
        let got = rank_plain(&s);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].kind, KIND_HELPER);
        assert_eq!(got[0].key, "helper:hs-1");
        assert_eq!(got[0].label, "Helper done: critique the plan");
        assert_eq!(got[0].why, "Finished: Read the plan; two gaps.");
        // A tap sends the owner's own words: the session id, never the helper's label or report.
        assert!(got[0].prompt.contains("hs-1"));
        assert!(!got[0].prompt.contains("critique"));
        assert!(!got[0].prompt.contains("two gaps"));
    }

    #[test]
    fn several_finished_helpers_become_one_count_and_one_dismissal_keeps_them_away() {
        let mut s = signals();
        s.helpers.push(helper("hs-2", "b", None));
        s.helpers.push(helper("hs-1", "a", None));
        let got = rank_plain(&s);
        assert_eq!(got[0].label, "2 helpers finished");
        assert_eq!(got[0].key, "helper:hs-2");
        let mut blocked = Blocked::default();
        blocked.keys.insert("helper:hs-2".into());
        assert!(rank(&s, &blocked, &HashSet::new()).is_empty());
        let muted = HashSet::from([KIND_HELPER.to_string()]);
        assert!(rank(&s, &Blocked::default(), &muted).is_empty());
    }

    #[test]
    fn a_finished_helper_comes_after_due_and_waiting_and_before_a_quiet_topic() {
        let mut s = signals();
        s.helpers.push(helper("hs-1", "a", None));
        s.topics.push(quiet("tp1", "Website fees page", 4));
        let kinds: Vec<_> = rank_plain(&s).iter().map(|x| x.kind).collect();
        assert_eq!(kinds, [KIND_HELPER, KIND_TOPIC]);
        s.due.push(due("t1", "Pay rent", "2026-12-03"));
        s.waiting.push(Waiting {
            id: "w1".into(),
            title: "Approve the plan".into(),
        });
        let kinds: Vec<_> = rank_plain(&s).iter().map(|x| x.kind).collect();
        assert_eq!(kinds, [KIND_DUE, KIND_WAITING]);
    }

    #[test]
    fn a_quiet_topic_with_a_summary_line_says_where_it_stands_on_the_long_press() {
        let mut s = signals();
        let mut t = quiet("tp1", "Website fees page", 4);
        t.line = Some("Fees are drafted; the Thursday price list is still open.".into());
        s.topics.push(t);
        let got = rank_plain(&s);
        assert_eq!(
            got[0].why,
            "Quiet for 4 days. Fees are drafted; the Thursday price list is still open."
        );
        // The request a tap sends does not carry it: the owner's words stay the owner's.
        assert!(!got[0].prompt.contains("Thursday"));
    }

    #[test]
    fn a_backup_gap_is_not_said_at_night() {
        let mut s = signals();
        s.backup = Some(gap());
        s.hour = 23;
        assert!(rank_plain(&s).is_empty());
    }

    #[test]
    fn nothing_is_said_at_night() {
        let mut s = signals();
        s.due.push(due("t1", "Pay rent", "2026-12-03"));
        for hour in [0, 3, 5, 22, 23] {
            s.hour = hour;
            assert!(rank_plain(&s).is_empty(), "hour {hour}");
        }
        s.hour = 6;
        assert_eq!(rank_plain(&s).len(), 1);
    }

    #[test]
    fn one_due_task_names_itself_and_asks_for_help_with_it() {
        let mut s = signals();
        s.due.push(due("t1", "Pay rent", "2026-12-03"));
        let got = rank_plain(&s);
        assert_eq!(got[0].label, "Due today: Pay rent");
        assert_eq!(got[0].key, "due:t1");
        assert!(got[0].prompt.contains("\"Pay rent\" is due today"));
        s.due[0].due = day("2026-12-01");
        let got = rank_plain(&s);
        assert_eq!(got[0].label, "Overdue: Pay rent");
        assert!(got[0].prompt.contains("overdue since Tue 1 Dec"));
    }

    #[test]
    fn several_due_tasks_become_one_count_keyed_by_the_most_urgent() {
        let mut s = signals();
        s.due.push(due("t2", "Call the plumber", "2026-12-03"));
        s.due.push(due("t1", "Pay rent", "2026-12-01"));
        let got = rank_plain(&s);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].label, "2 tasks due or overdue");
        assert_eq!(got[0].key, "due:t1");
    }

    #[test]
    fn tomorrows_tasks_wait_for_the_evening() {
        let mut s = signals();
        s.due.push(due("t1", "Send the invoice", "2026-12-04"));
        assert!(rank_plain(&s).is_empty());
        s.hour = 18;
        assert_eq!(rank_plain(&s)[0].label, "Tomorrow: Send the invoice");
    }

    #[test]
    fn long_titles_are_cut_to_a_pill() {
        let mut s = signals();
        s.due.push(due(
            "t1",
            "Renew the business permit with the municipal council office",
            "2026-12-03",
        ));
        let label = &rank_plain(&s)[0].label;
        assert!(label.chars().count() <= LABEL_MAX, "{label}");
        assert!(label.ends_with('…'));
        assert!(label.starts_with("Due today: Renew the business"));
    }

    #[test]
    fn what_waits_on_the_owner_follows_the_due_tasks_and_two_is_the_most() {
        let mut s = signals();
        s.due.push(due("t1", "Pay rent", "2026-12-03"));
        s.waiting.push(Waiting {
            id: "w1".into(),
            title: "Approve the budget".into(),
        });
        s.waiting.push(Waiting {
            id: "w2".into(),
            title: "Review the copy".into(),
        });
        s.matters.push(Matter {
            text: "call Sarah about the van".into(),
            message_ref: Some("m:aaaa1111".into()),
            as_of: "2026-11-20".into(),
        });
        let got = rank_plain(&s);
        assert_eq!(got.len(), MAX);
        assert_eq!(got[0].kind, KIND_DUE);
        assert_eq!(got[1].kind, KIND_WAITING);
        assert_eq!(got[1].label, "2 things wait on you");
    }

    #[test]
    fn an_open_matter_comes_up_only_when_it_is_neither_fresh_nor_stale() {
        let mut s = signals();
        let matter = |as_of: &str| Matter {
            text: "call Sarah about the van".into(),
            message_ref: Some("m:aaaa1111".into()),
            as_of: as_of.into(),
        };
        for (as_of, shown) in [
            ("2026-12-03", false),
            ("2026-12-02", true),
            ("2026-11-03", true),
            ("2026-11-02", false),
            ("not a day", false),
        ] {
            s.matters = vec![matter(as_of)];
            assert_eq!(rank_plain(&s).len() == 1, shown, "{as_of}");
        }
        s.matters = vec![matter("2026-11-20")];
        let got = rank_plain(&s);
        assert_eq!(got[0].label, "Pick up: call Sarah about the van");
        assert_eq!(got[0].key, "matter:m:aaaa1111");
    }

    #[test]
    fn a_closed_matter_gives_way_to_the_next_one() {
        let mut s = signals();
        s.matters = vec![
            Matter {
                text: "call Sarah about the van".into(),
                message_ref: Some("m:aaaa1111".into()),
                as_of: "2026-11-20".into(),
            },
            Matter {
                text: "renew the permit".into(),
                message_ref: Some("m:bbbb2222".into()),
                as_of: "2026-11-18".into(),
            },
        ];
        let mut blocked = Blocked::default();
        blocked.keys.insert("matter:m:aaaa1111".into());
        let got = rank(&s, &blocked, &HashSet::new());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].label, "Pick up: renew the permit");
    }

    #[test]
    fn a_matter_that_a_task_already_covers_is_not_said_twice() {
        let mut s = signals();
        s.due
            .push(due("t1", "Call Sarah about the van", "2026-12-03"));
        s.matters.push(Matter {
            text: "call Sarah about the van".into(),
            message_ref: None,
            as_of: "2026-11-20".into(),
        });
        let got = rank_plain(&s);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].kind, KIND_DUE);
    }

    #[test]
    fn answered_ignored_and_hidden_things_stay_away() {
        let mut s = signals();
        s.due.push(due("t1", "Pay rent", "2026-12-03"));
        s.waiting.push(Waiting {
            id: "w1".into(),
            title: "Approve the budget".into(),
        });
        let mut blocked = Blocked::default();
        blocked.keys.insert("due:t1".into());
        let got = rank(&s, &blocked, &HashSet::new());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].kind, KIND_WAITING);
        let mut blocked = Blocked::default();
        blocked.kinds.insert(KIND_WAITING.into());
        let muted: HashSet<String> = [KIND_DUE.to_string()].into();
        assert!(rank(&s, &blocked, &muted).is_empty());
    }

    #[test]
    fn every_label_fits_and_no_text_has_an_em_dash() {
        let mut s = signals();
        s.hour = 18;
        s.due.push(due("t1", &"x ".repeat(80), "2026-11-01"));
        s.waiting.push(Waiting {
            id: "w".into(),
            title: "y ".repeat(80),
        });
        s.matters.push(Matter {
            text: "z ".repeat(80),
            message_ref: None,
            as_of: "2026-11-20".into(),
        });
        for x in rank_plain(&s) {
            assert!(x.label.chars().count() <= LABEL_MAX, "{}", x.label);
            assert!(!format!("{}{}{}", x.label, x.prompt, x.why).contains('\u{2014}'));
        }
    }

    fn queue(waiting: i64, would_pass: Option<i64>) -> Option<ReviewQueue> {
        Some(ReviewQueue {
            waiting,
            would_pass,
        })
    }

    #[test]
    fn a_long_review_queue_is_one_card_with_the_count_and_what_would_pass() {
        let mut s = signals();
        s.review = queue(811, Some(603));
        let got = rank_plain(&s);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].kind, KIND_REVIEW);
        assert_eq!(got[0].key, "review:2026-W49");
        assert_eq!(got[0].label, "811 to review, 603 would pass");
        assert_eq!(
            got[0].why,
            "811 tasks wait for review; 603 of them would pass on the facts alone"
        );
        assert!(got[0].prompt.contains("Do not change anything until I say"));
        // The next week is a new card; the same week keeps one key.
        s.today = day("2026-12-10");
        assert_eq!(rank_plain(&s)[0].key, "review:2026-W50");
    }

    #[test]
    fn without_a_plan_or_with_nothing_passing_the_card_only_counts() {
        for would_pass in [None, Some(0)] {
            let mut s = signals();
            s.review = queue(811, would_pass);
            let got = rank_plain(&s);
            assert_eq!(got[0].label, "811 tasks wait for review");
            assert!(!got[0].why.contains("would pass"));
        }
    }

    #[test]
    fn a_short_queue_says_nothing_and_a_dismissed_or_hidden_card_stays_away() {
        let mut s = signals();
        s.review = queue(REVIEW_MIN - 1, Some(4));
        assert!(rank_plain(&s).is_empty());
        s.review = queue(REVIEW_MIN, None);
        assert_eq!(rank_plain(&s).len(), 1);
        let mut blocked = Blocked::default();
        blocked.keys.insert("review:2026-W49".into());
        assert!(rank(&s, &blocked, &HashSet::new()).is_empty());
        let muted = HashSet::from([KIND_REVIEW.to_string()]);
        assert!(rank(&s, &Blocked::default(), &muted).is_empty());
    }

    #[test]
    fn the_review_card_gives_way_to_due_tasks_and_what_waits_on_the_owner() {
        let mut s = signals();
        s.review = queue(811, Some(603));
        s.due.push(due("t1", "Pay rent", "2026-12-03"));
        s.waiting.push(Waiting {
            id: "w1".into(),
            title: "Approve the plan".into(),
        });
        let kinds: Vec<_> = rank_plain(&s).iter().map(|x| x.kind).collect();
        assert_eq!(kinds, [KIND_DUE, KIND_WAITING], "two is the most");
        s.waiting.clear();
        let kinds: Vec<_> = rank_plain(&s).iter().map(|x| x.kind).collect();
        assert_eq!(kinds, [KIND_DUE, KIND_REVIEW]);
    }

    #[test]
    fn every_kind_has_words_for_settings() {
        for kind in KINDS {
            assert!(kind_says(kind).is_some(), "{kind}");
        }
        assert_eq!(kind_says("dated_todo"), None);
    }

    #[test]
    fn cap_cuts_at_a_word_and_leaves_short_text_alone() {
        assert_eq!(cap("short", 40), "short");
        assert_eq!(cap("  spaced \n out  ", 40), "spaced out");
        assert_eq!(cap("alpha beta gamma delta", 14), "alpha beta…");
    }
}
