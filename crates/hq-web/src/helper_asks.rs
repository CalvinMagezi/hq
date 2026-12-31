//! What an answer to a helper's card does (`session_driver::desk`): what the owner tapped or typed
//! is passed down to the helper, so they never open its screen. The key says which session and
//! which dialog; a helper that has moved on is never typed into.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use hq_core::ask::{Answers, AskQuestion};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use hq_db::owner_asks::Ask;
use hq_tools::harness_session::answer::{self, Answerer, Choice};
use serde_json::{Value, json};

use crate::WsState;

pub(crate) const PREFIX: &str = "helper-ask:";
/// The scope a helper's card carries; it belongs to no chat.
pub(crate) const SCOPE: &str = "helper";

pub(crate) fn key(session_id: &str, block: i64, seq: u64) -> String {
    format!("{PREFIX}{session_id}:{block}:{seq}")
}

/// `(session, block, dialog number)`; the number is 0 when HQ could not read a dialog.
pub(crate) fn parse_key(key: &str) -> Option<(&str, i64, u64)> {
    let mut parts = key.strip_prefix(PREFIX)?.rsplitn(3, ':');
    let seq = parts.next()?.parse().ok()?;
    let block = parts.next()?.parse().ok()?;
    Some((parts.next()?, block, seq))
}

/// What the helper is to be told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Told {
    Option(u32),
    /// Turn the dialog down, with these words if any.
    No(Option<String>),
    Text(String),
    Stop,
}

/// The owner's answer as something to do. Their own words win over a tapped option.
pub(crate) fn told(question: &AskQuestion, answers: &Answers, has_dialog: bool) -> Option<Told> {
    let answer = answers.get(&question.id)?;
    if let Some(words) = answer.other.as_deref().filter(|w| !w.trim().is_empty()) {
        let words = words.trim().to_string();
        return Some(match has_dialog {
            true => Told::No(Some(words)),
            false => Told::Text(words),
        });
    }
    let picked = answer.options.first()?;
    match picked.as_str() {
        "stop" => Some(Told::Stop),
        "no" => Some(Told::No(None)),
        id if id.starts_with('d') => id[1..].parse().ok().map(Told::Option),
        id => question
            .options
            .iter()
            .find(|o| o.id == id)
            .map(|o| Told::Text(o.label.clone())),
    }
}

/// The helper's side of an answer. Every call blocks on the host.
pub(crate) trait Reach {
    fn answer(&self, session: &str, seq: u64, choice: Choice) -> Result<()>;
    fn send(&self, session: &str, text: &str) -> Result<()>;
    /// Leaves a prompt HQ cannot read, so that words can be typed after it.
    fn back_out(&self, session: &str) -> Result<()>;
    fn stop(&self, session: &str) -> Result<()>;
}

struct Host(Arc<Database>);

impl Reach for Host {
    fn answer(&self, session: &str, seq: u64, choice: Choice) -> Result<()> {
        answer::answer(&self.0, session, seq, choice, Answerer::Owner, None).map(drop)
    }

    fn send(&self, session: &str, text: &str) -> Result<()> {
        hq_tools::harness_session::send(&self.0, session, text, None, Answerer::Owner).map(drop)
    }

    fn back_out(&self, session: &str) -> Result<()> {
        let keys = vec!["esc".to_string()];
        hq_tools::harness_session::send_keys(&self.0, session, &keys, None, Answerer::Owner)?;
        std::thread::sleep(std::time::Duration::from_secs(2));
        Ok(())
    }

    fn stop(&self, session: &str) -> Result<()> {
        hq_tools::harness_session::stop(&self.0, session).map(drop)
    }
}

/// Passes one answer to the helper, if it still waits at what the card showed.
pub(crate) fn deliver(
    db: &Database,
    reach: &dyn Reach,
    ask: &Ask,
    answers: &Answers,
) -> Result<()> {
    let (session, block, seq) = parse_key(&ask.dedup_key).context("not a helper's question")?;
    let questions: Vec<AskQuestion> = serde_json::from_str(&ask.questions_json)?;
    let told = questions
        .first()
        .and_then(|q| told(q, answers, seq != 0))
        .context("the answer picks nothing")?;
    if told == Told::Stop {
        return reach.stop(session);
    }
    let row = db
        .with_conn(|c| registry::get(c, session))?
        .context("the helper is gone")?;
    let now_at = db.with_conn(|c| hq_db::helper_desk::latest_block(c, session))?;
    if row.status != registry::STATUS_RUNNING || now_at != Some(block) {
        bail!("the helper has moved on since it asked");
    }
    match told {
        Told::Option(id) => reach.answer(session, seq, Choice::Option(id)),
        Told::No(words) => reach.answer(session, seq, Choice::Decline(words)),
        Told::Text(words) => {
            if reach.send(session, &words).is_ok() {
                return Ok(());
            }
            reach.back_out(session)?;
            reach.send(session, &words)
        }
        Told::Stop => Ok(()),
    }
}

/// The extra fields for the answer's response, or `None` when the ask is not a helper's.
pub(crate) async fn after_answer(state: &WsState, ask: &Ask, answers: &Answers) -> Option<Value> {
    parse_key(&ask.dedup_key)?;
    let db = Arc::new(state.db.clone());
    let (ask, answers, host) = (ask.clone(), answers.clone(), Host(db.clone()));
    let title = ask.title.clone();
    let id = ask.id.clone();
    let sent = tokio::task::spawn_blocking(move || deliver(&db, &host, &ask, &answers)).await;
    let failed = match sent {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(format!("{e:#}")),
        Err(e) => Some(e.to_string()),
    };
    if let Some(why) = &failed {
        // Said, never swallowed: the card reads as answered.
        let item = ValueItem::new(
            "owner-ask",
            ValueKind::Fyi,
            "Your answer did not reach the helper",
            format!("{title}\n\n{why}"),
        )
        .with_dedup_key(format!("helper-answer-lost-{id}"));
        let _ = hq_db::value_items::emit(&state.db, &item);
    }
    state.announce_change("tasks");
    Some(json!({ "helper": { "told": failed.is_none() } }))
}

#[cfg(test)]
mod tests;
