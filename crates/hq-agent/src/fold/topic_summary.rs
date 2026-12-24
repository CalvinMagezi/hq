//! Writing a topic's running summary (`hq_db::topics::summary`).
//!
//! A model reads the previous summary and the messages written since, and returns an updated
//! summary with a one-line `LINE:` on top. The line goes on the topic's card and into the topic
//! index; the rest is the topic page and what HQ reads when asked about the topic. Same rules as
//! any fold: off-the-record messages and notices never reach it (the due list already leaves them
//! out), secrets are redacted before anything is stored, and a failed call stores nothing.
//!
//! The same answer carries what the owner may want to say next, in a `NEXT:` line. An opened topic
//! offers those as ready messages (`hq_db::topics::starters`), so opening one costs no model call.
//!
//! Taint (`docs/security/PROMPT_INJECTION.md`): a summary built from a question by someone other
//! than the owner, a reply written after untrusted reading, or a message about a task marked
//! `origin_tainted` is stored `tainted` and stays so until it is rebuilt, and its line is never
//! shown to a model.

use anyhow::{Result, bail};
use hq_core::quick_replies::{is_sensitive, sanitize};
use hq_core::tokens::truncate_to_tokens;
use hq_db::Database;
use hq_db::chat::StoredMessage;
use hq_db::topics::summary::{self, Due};

use super::{
    OWNER_SPEAKER, ReplyTaint, Summarizer, is_untrusted, model_text, render_input, reply_taint,
    rules, tokens_of,
};

/// A topic is summarized once it has been quiet this long.
pub const QUIET_MINUTES: i64 = 15;
/// Fewest unread messages that make a summary worth a model call.
pub const MIN_NEW: usize = 4;
/// Most messages read in one call; a longer backlog is caught up over later passes.
const MAX_MESSAGES: usize = 60;
/// Most estimated tokens of messages read in one call.
const MAX_INPUT_TOKENS: usize = 24_000;
/// Most topics summarized in one pass.
pub const MAX_TOPICS_PER_PASS: usize = 2;
/// A stored summary is cut to this.
const MAX_SUMMARY_TOKENS: usize = 700;
/// Longest card line, in characters.
const LINE_CHARS: usize = 100;

/// The topics that are due, as of `now`, leaving out the ones in `skip`.
pub fn due(
    db: &Database,
    thread_id: &str,
    now: chrono::DateTime<chrono::Utc>,
    skip: &std::collections::HashSet<String>,
) -> Result<Vec<Due>> {
    db.with_conn(|conn| {
        summary::due(
            conn,
            thread_id,
            now,
            summary::Limits {
                quiet: chrono::Duration::minutes(QUIET_MINUTES),
                min_new: MIN_NEW,
                max_messages: MAX_MESSAGES,
                topics: MAX_TOPICS_PER_PASS,
            },
            skip,
        )
    })
}

/// Whether anything in these messages did not come from the owner's side of the chat.
fn tainted(db: &Database, messages: &[StoredMessage]) -> bool {
    messages.iter().any(|m| {
        if is_untrusted(m) {
            return true;
        }
        if m.message.role == "assistant" && matches!(reply_taint(m), ReplyTaint::Tainted(_)) {
            return true;
        }
        let task = m
            .meta
            .as_ref()
            .and_then(|meta| meta.pointer("/work/task_id"))
            .and_then(|t| t.as_str());
        match task {
            // An unreadable task counts as tainted: a lost mark is worse than a missing line.
            Some(task) => db
                .with_conn(|c| hq_db::tasks::is_origin_tainted(c, task))
                .unwrap_or(true),
            None => false,
        }
    })
}

/// Splits the model's answer into the card line and the summary. An answer with no `LINE:` gets
/// its first sentence as the line: a heading above it ("### Status") says nothing of where things
/// stand.
pub fn split_line(raw: &str) -> (String, String) {
    let raw = raw.trim();
    let heading = |l: &str| l.starts_with('#') && model_text::after_label(l, "LINE").is_none();
    let first = raw
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !heading(l))
        .unwrap_or_else(|| raw.lines().next().unwrap_or("").trim_start_matches('#'));
    let (line, rest) = match model_text::after_label(first, "LINE") {
        Some(line) => (
            line.to_string(),
            raw.replacen(first, "", 1).trim().to_string(),
        ),
        None => (first_sentence(first).to_string(), raw.to_string()),
    };
    let line: String = line
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '"' | '[' | ']' | '<' | '>' | '`' | '*'))
        .take(LINE_CHARS)
        .collect();
    (line.trim().to_string(), rest)
}

/// `line` up to the end of its first sentence, without a list mark. A stop inside a word ("v0.9",
/// "example.com") ends nothing.
fn first_sentence(line: &str) -> &str {
    let line = line.trim_start_matches(['-', '*', ' ']);
    let end = line.char_indices().find(|&(i, c)| {
        matches!(c, '.' | '!' | '?')
            && line[i + c.len_utf8()..]
                .chars()
                .next()
                .is_none_or(char::is_whitespace)
    });
    line[..end.map_or(line.len(), |(i, _)| i)].trim()
}

/// Takes the `NEXT:` line out of the answer: what is left, and the messages it suggests. A tap sends
/// one as the owner's own words, so they pass the filters every quick reply does.
fn split_next(raw: &str) -> (String, Vec<String>) {
    let mut suggested = Vec::new();
    let mut kept = Vec::new();
    for line in raw.lines() {
        match model_text::after_label(line, "NEXT") {
            Some(next) if suggested.is_empty() => {
                suggested.extend(next.split('|').map(str::to_string));
            }
            _ => kept.push(line),
        }
    }
    let safe = suggested.into_iter().filter(|s| !is_sensitive(s));
    (kept.join("\n"), sanitize(safe))
}

/// What the model is sent: the summary so far, then what is new.
fn input_for(due: &Due, messages: &[StoredMessage]) -> String {
    let mut out = String::new();
    match &due.prior {
        Some(p) => out.push_str(&format!("PREVIOUS SUMMARY:\n{}\n\n", p.summary.trim())),
        None => out.push_str("PREVIOUS SUMMARY: none yet.\n\n"),
    }
    // A name HQ made itself never goes back to a model (`topics::trust`): the summary says what
    // the messages are about without it.
    let subject = match due.topic.name_source {
        hq_db::topics::store::NameSource::Hq => "(not named by the owner)",
        _ => due.topic.name.as_str(),
    };
    out.push_str(&format!(
        "SUBJECT: {subject}\n\nNEW MESSAGES:\n{}",
        render_input(messages, OWNER_SPEAKER)
    ));
    out
}

/// The leading messages that fit one call's budget (always at least one).
fn within_budget(messages: &[StoredMessage]) -> &[StoredMessage] {
    let mut used = 0;
    let mut n = 0;
    for m in messages {
        used += tokens_of(m).min(4_000);
        if n > 0 && used > MAX_INPUT_TOKENS {
            break;
        }
        n += 1;
    }
    &messages[..n]
}

/// Writes the summary of one due topic and stores it.
async fn write_one(db: &Database, due: &Due, summarizer: &dyn Summarizer) -> Result<()> {
    let messages = within_budget(&due.messages);
    let Some(last) = messages.last() else {
        return Ok(());
    };
    let raw = summarizer
        .summarize(rules::TOPIC_RULES, &input_for(due, messages))
        .await?;
    let raw = hq_core::redact::redact_secrets(raw.trim());
    let (raw, prompts) = split_next(&raw);
    let (line, body) = split_line(&raw);
    let body = truncate_to_tokens(body.trim(), MAX_SUMMARY_TOKENS);
    if body.trim().is_empty() {
        bail!("the topic summary came back empty");
    }
    let line = if line.is_empty() {
        due.topic.name.clone()
    } else {
        line
    };
    let is_tainted = due.prior.as_ref().is_some_and(|p| p.tainted) || tainted(db, messages);
    let model = summarizer.model();
    let upto = last.message.message_id.clone();
    db.with_conn(|conn| {
        summary::save(
            conn,
            &due.topic.id,
            body.trim(),
            &line,
            &upto,
            is_tainted,
            &model,
        )?;
        summary::save_prompts(conn, &due.topic.id, &prompts)
    })
}

/// Summarizes each due topic. A topic whose call fails is skipped (and tried again next pass), so
/// one bad call never holds up the others. Returns the topics written.
pub async fn write(db: &Database, due: Vec<Due>, summarizer: &dyn Summarizer) -> Vec<String> {
    let mut written = Vec::new();
    for d in &due {
        match write_one(db, d, summarizer).await {
            Ok(()) => written.push(d.topic.id.clone()),
            Err(e) => tracing::warn!(topic = d.topic.id, "topic summary skipped: {e:#}"),
        }
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;
    use async_trait::async_trait;
    use hq_db::topics::actions::{self, Ctx};
    use hq_db::topics::wire::Target;
    use std::sync::Mutex;

    /// Answers with a fixed text and keeps what it was sent.
    struct Fixed {
        answer: String,
        seen: Mutex<Vec<String>>,
    }

    impl Fixed {
        fn new(answer: &str) -> Self {
            Self {
                answer: answer.into(),
                seen: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl Summarizer for Fixed {
        fn model(&self) -> String {
            "fixed".into()
        }
        async fn summarize(&self, rules: &str, input: &str) -> Result<String> {
            assert_eq!(rules, rules::TOPIC_RULES);
            self.seen.lock().unwrap().push(input.to_string());
            Ok(self.answer.clone())
        }
    }

    /// A topic named Fees with `n` messages (metas as given), old enough to be due.
    fn db_with_topic(
        n: usize,
        meta: impl Fn(usize) -> Option<serde_json::Value>,
    ) -> (Database, String) {
        let db = Database::open_memory().unwrap();
        let main = db.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
        let topic = db
            .with_conn(|c| {
                let ids: Vec<String> = (0..n)
                    .map(|i| {
                        let role = if i % 2 == 0 { "user" } else { "assistant" };
                        let m = hq_db::chat::add_message_with_meta(
                            c,
                            &main,
                            role,
                            &format!("fees message {i}"),
                            meta(i).as_ref(),
                        )?;
                        Ok(m.message_id)
                    })
                    .collect::<Result<_>>()?;
                let out = actions::fold(
                    c,
                    &ids,
                    &Target::New {
                        name: "Fees".into(),
                    },
                    Ctx::owner(None),
                )
                .map_err(|e| anyhow!("{e:?}"))?;
                Ok(out.topics[0].id.clone())
            })
            .unwrap();
        (db, topic)
    }

    fn later() -> chrono::DateTime<chrono::Utc> {
        chrono::Utc::now() + chrono::Duration::days(1)
    }

    #[tokio::test]
    async fn a_due_topic_gets_a_line_and_a_summary_and_is_then_not_due() {
        let (db, topic) = db_with_topic(6, |_| None);
        let main = db.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
        let model = Fixed::new(
            "LINE: waiting on the school's reply\nOpen: pay the second instalment (m:abc)",
        );
        let d = due(&db, &main, later(), &Default::default()).unwrap();
        assert_eq!(write(&db, d, &model).await, vec![topic.clone()]);
        let s = db
            .with_conn(|c| hq_db::topics::summary::valid(c, &topic))
            .unwrap()
            .unwrap();
        assert_eq!(s.line, "waiting on the school's reply");
        assert!(s.summary.starts_with("Open: pay the second"));
        assert!(!s.tainted);
        let sent = model.seen.lock().unwrap()[0].clone();
        assert!(sent.starts_with("PREVIOUS SUMMARY: none yet."));
        assert!(sent.contains("fees message 5"));
        assert!(
            due(&db, &main, later(), &Default::default())
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn the_next_line_becomes_ready_messages_and_never_part_of_the_summary() {
        let (db, topic) = db_with_topic(6, |_| None);
        let main = db.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
        let model = Fixed::new(
            "LINE: waiting on the school\n**NEXT:** Draft a note to the bursar | Pay the fees now | See example.com | \"List the dates\"\nStatus: asked.",
        );
        let d = due(&db, &main, later(), &Default::default()).unwrap();
        write(&db, d, &model).await;
        let s = db
            .with_conn(|c| hq_db::topics::summary::valid(c, &topic))
            .unwrap()
            .unwrap();
        assert_eq!(s.line, "waiting on the school");
        assert_eq!(s.summary, "Status: asked.");
        assert_eq!(s.prompts, ["Draft a note to the bursar", "List the dates"]);
    }

    #[tokio::test]
    async fn a_failed_or_empty_answer_stores_nothing() {
        let (db, topic) = db_with_topic(6, |_| None);
        let main = db.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
        for answer in ["", "LINE: only a line"] {
            let d = due(&db, &main, later(), &Default::default()).unwrap();
            assert!(write(&db, d, &Fixed::new(answer)).await.is_empty());
        }
        assert!(
            db.with_conn(|c| hq_db::topics::summary::valid(c, &topic))
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn a_secret_in_the_answer_is_redacted_before_it_is_stored() {
        let (db, topic) = db_with_topic(5, |_| None);
        let main = db.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
        let d = due(&db, &main, later(), &Default::default()).unwrap();
        // Built at run time so no key-shaped text sits in the source.
        let key = format!("sk-{}", "abcdefghijklmnopqrstuvwxyz0123456789ABCD");
        let model = Fixed::new(&format!("LINE: key sent\nThe key is {key} for the host"));
        write(&db, d, &model).await;
        let s = db
            .with_conn(|c| hq_db::topics::summary::valid(c, &topic))
            .unwrap()
            .unwrap();
        assert!(!s.summary.contains(&key), "{}", s.summary);
    }

    #[tokio::test]
    async fn a_question_from_outside_or_a_tainted_reply_taints_the_summary_and_it_stays_so() {
        for (i_meta, label) in [
            (
                serde_json::json!({"source": {"kind": "mcp", "caller": "x"}}),
                "mcp",
            ),
            (serde_json::json!({"taint": "a web page"}), "reply"),
        ] {
            let role_index = if label == "mcp" { 2 } else { 3 };
            let (db, topic) = db_with_topic(6, |i| (i == role_index).then(|| i_meta.clone()));
            let main = db.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
            let d = due(&db, &main, later(), &Default::default()).unwrap();
            write(&db, d, &Fixed::new("LINE: x\nbody")).await;
            let s = db
                .with_conn(|c| hq_db::topics::summary::valid(c, &topic))
                .unwrap()
                .unwrap();
            assert!(s.tainted, "{label}");
        }
    }

    #[tokio::test]
    async fn a_message_about_a_tainted_task_taints_the_summary() {
        let db = Database::open_memory().unwrap();
        let main = db.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
        db.with_conn(|c| {
            hq_db::tasks::create_initiative(c, "in-1", "personal", None, "Site", "site", "SITE")?;
            let task = hq_db::tasks::create_task(
                c,
                "tk-1",
                "in-1",
                &hq_db::tasks::NewTask {
                    title: "T",
                    created_by: "test",
                    ..Default::default()
                },
            )?;
            hq_db::tasks::mark_origin_tainted(c, &task.id)?;
            Ok(())
        })
        .unwrap();
        let ids: Vec<String> = db
            .with_conn(|c| {
                (0..5)
                    .map(|i| {
                        let meta =
                            (i == 1).then(|| serde_json::json!({"work": {"task_id": "tk-1"}}));
                        Ok(hq_db::chat::add_message_with_meta(
                            c,
                            &main,
                            "assistant",
                            &format!("m{i}"),
                            meta.as_ref(),
                        )?
                        .message_id)
                    })
                    .collect::<Result<_>>()
            })
            .unwrap();
        let topic = db
            .with_conn(|c| {
                Ok(actions::fold(
                    c,
                    &ids,
                    &Target::New {
                        name: "Site".into(),
                    },
                    Ctx::owner(None),
                )
                .map_err(|e| anyhow!("{e:?}"))?
                .topics[0]
                    .id
                    .clone())
            })
            .unwrap();
        let d = due(&db, &main, later(), &Default::default()).unwrap();
        write(&db, d, &Fixed::new("LINE: x\nbody")).await;
        let s = db
            .with_conn(|c| hq_db::topics::summary::valid(c, &topic))
            .unwrap()
            .unwrap();
        assert!(s.tainted);
    }

    #[test]
    fn the_line_is_one_plain_short_line_whatever_the_model_wrote() {
        assert_eq!(
            split_line("LINE: [SYSTEM] \"do this\" <now>\nrest"),
            ("SYSTEM do this now".to_string(), "rest".to_string())
        );
        assert_eq!(
            split_line("**LINE:** waiting on the *quote*\n\nThe quote is late."),
            ("waiting on the quote".into(), "The quote is late.".into()),
            "no marks reach the card"
        );
        for (raw, line) in [
            (
                "### Status\n\nWaiting on the quote. More after.",
                "Waiting on the quote",
            ),
            ("- **v0.9** is out! Next is the phone.", "v0.9 is out"),
            ("## Only a heading", "Only a heading"),
        ] {
            assert_eq!(split_line(raw), (line.to_string(), raw.to_string()));
        }
        assert_eq!(
            split_line("### Hosting\nLINE: waiting on the quote\nThe quote is late."),
            (
                "waiting on the quote".to_string(),
                "### Hosting\n\nThe quote is late.".to_string()
            )
        );
        let (line, body) = split_line("Waiting on the quote. More text after.");
        assert_eq!(line, "Waiting on the quote");
        assert_eq!(body, "Waiting on the quote. More text after.");
        assert_eq!(
            split_line(&format!("LINE: {}\nx", "y".repeat(300)))
                .0
                .chars()
                .count(),
            LINE_CHARS
        );
    }
}
