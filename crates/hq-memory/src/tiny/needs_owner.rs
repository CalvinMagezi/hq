//! The `needs_owner` site. Whether a message HQ wrote on its own needs the owner is a rule today
//! (`Needs you:`), so there is no model answer to compare with. The reference is read off the main
//! chat afterwards: `needs` when the owner's next message came within [`ANSWER_WINDOW`] and before
//! HQ wrote anything else, `fyi` otherwise. A message the owner was away for says nothing either
//! way and is left out.
//!
//! This is a proxy. An unrelated message soon after counts as `needs`, and a question answered
//! the next morning counts as `fyi`. A head that clears the bar against it still needs a check
//! against real judgments before it decides an alert.

use super::observe::label_in_turn;
use super::site::NEEDS_OWNER;
use chrono::{DateTime, Duration, Utc};
use hq_db::Database;
use hq_db::tiny_shadow::{self, ChatLine};

/// A message the owner sends this soon after counts as an answer to it.
const ANSWER_WINDOW_MINUTES: i64 = 60;
/// With no message from the owner for this long after, they were away.
const AWAY_AFTER_HOURS: i64 = 12;
/// How far back a sweep reads, so a restart or a late model download loses little.
const LOOKBACK_DAYS: i64 = 3;
const SWEEP_EVERY_SECS: u64 = 30 * 60;

/// The messages that can be judged by `now`, each with its label.
fn judge(lines: &[ChatLine], now: DateTime<Utc>) -> Vec<(&str, &'static str)> {
    let window = Duration::minutes(ANSWER_WINDOW_MINUTES);
    let away = Duration::hours(AWAY_AFTER_HOURS);
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if !line.on_its_own || line.content.trim().is_empty() {
            continue;
        }
        let answered = lines
            .get(i + 1)
            .is_some_and(|n| n.from_owner && n.at - line.at <= window);
        if answered {
            out.push((line.content.as_str(), "needs"));
        } else if now - line.at >= window
            && lines[i + 1..]
                .iter()
                .any(|l| l.from_owner && l.at - line.at <= away)
        {
            out.push((line.content.as_str(), "fyi"));
        }
    }
    out
}

/// Judges the main chat's recent messages and records the ones not seen before.
async fn sweep(db: &Database) {
    let since = Utc::now() - Duration::days(LOOKBACK_DAYS);
    let lines = db.with_conn(|c| {
        let main = hq_db::chat::main_thread(c)?;
        tiny_shadow::chat_lines(c, &main.thread_id, since)
    });
    match lines {
        Ok(lines) => {
            for (content, label) in judge(&lines, Utc::now()) {
                label_in_turn(db, &NEEDS_OWNER, content, label).await;
            }
        }
        Err(e) => tracing::debug!(error = %e, "tiny needs-owner sweep could not read the chat"),
    }
}

/// Sweeps now and then for as long as the server runs.
pub fn spawn(db: Database) {
    let every = std::time::Duration::from_secs(SWEEP_EVERY_SECS);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        loop {
            tick.tick().await;
            sweep(&db).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line(content: &str, from_owner: bool, minutes: i64, t0: DateTime<Utc>) -> ChatLine {
        ChatLine {
            from_owner,
            on_its_own: !from_owner,
            content: content.into(),
            at: t0 + Duration::minutes(minutes),
        }
    }

    #[test]
    fn an_answer_soon_after_is_needs_and_only_for_the_latest_message() {
        let t0 = Utc::now() - Duration::days(1);
        let lines = [
            line("tests pass", false, 0, t0),
            line("Needs you: which repo?", false, 5, t0),
            line("the second one", true, 9, t0),
        ];
        assert_eq!(
            judge(&lines, Utc::now()),
            vec![("tests pass", "fyi"), ("Needs you: which repo?", "needs")]
        );
    }

    #[test]
    fn a_late_answer_is_fyi_and_an_absent_owner_says_nothing() {
        let t0 = Utc::now() - Duration::days(2);
        let late = [line("done", false, 0, t0), line("morning", true, 90, t0)];
        assert_eq!(judge(&late, Utc::now()), vec![("done", "fyi")]);
        let away = [line("done", false, 0, t0), line("hi", true, 13 * 60, t0)];
        assert!(judge(&away, Utc::now()).is_empty());
        // Too soon to call it unanswered.
        let now = t0 + Duration::minutes(10);
        let fresh = [line("done", false, 0, t0)];
        assert!(judge(&fresh, now).is_empty());
    }

    #[test]
    fn only_what_hq_wrote_on_its_own_is_read_and_never_off_the_record() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let main = hq_db::chat::main_thread(c)?.thread_id;
            let add = |role: &str, text: &str, meta: serde_json::Value| {
                hq_db::chat::add_message_with_meta(c, &main, role, text, Some(&meta))
            };
            add("assistant", "a reply to you", json!({"taint": null}))?;
            add(
                "assistant",
                "helper notice",
                json!({"driver": {"mode": "update"}}),
            )?;
            add(
                "assistant",
                "edge finished",
                json!({"driver": {"mode": "update"}, "for_owner": true}),
            )?;
            add(
                "assistant",
                "routine",
                json!({"driver": {"mode": "routine"}}),
            )?;
            add(
                "user",
                "asked by a client",
                json!({"source": {"kind": "mcp"}}),
            )?;
            add("user", "typed", json!({"source": "voice"}))?;
            let hidden = add("assistant", "off", json!({"driver": {"mode": "update"}}))?;
            c.execute(
                "UPDATE chat_messages SET off_record = 1 WHERE message_id = ?1",
                [&hidden.message_id],
            )?;
            let lines = tiny_shadow::chat_lines(c, &main, Utc::now() - Duration::hours(1))?;
            let own: Vec<&str> = lines
                .iter()
                .filter(|l| l.on_its_own)
                .map(|l| l.content.as_str())
                .collect();
            assert_eq!(own, ["helper notice"]);
            let owner: Vec<&str> = lines
                .iter()
                .filter(|l| l.from_owner)
                .map(|l| l.content.as_str())
                .collect();
            assert_eq!(owner, ["typed"]);
            assert_eq!(lines.len(), 6, "the off-the-record line is not read");
            Ok(())
        })
        .unwrap();
    }
}
