//! `/api/talk`: HQ's own side of a live spoken talk (`docs/LIVE_TALK.md`). It keeps the words,
//! looks things up, takes on work in the owner's own words, tells how that work is going, and
//! leaves one card in the main chat at the end. Sound never comes here.
//!
//! The quick model on the owner's computer decides that something is handed over. It never writes
//! what: `hand` names a saved line of the owner's, and that line is what HQ gets. Nothing here can
//! answer a request that waits for the owner (a test reads this file and `ws/talk.rs` for it). What
//! a spoken word may settle is in `cards`, with its rules.

mod cards;
mod cloud;
mod live;
mod plans;
mod steady;

pub(crate) use cards::{answer_handler, cards_handler, decline_handler, pick_handler};
pub(crate) use cloud::{change_settings_handler, settings_handler};
pub(crate) use live::live_handler;
pub(crate) use plans::{earlier_handler, plan_handler};

use std::path::{Component, Path};
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, Datelike, TimeZone, Utc};
use hq_db::chat::StoredMessage;
use hq_db::chat_snippet;
use hq_db::talks::{self, Line, Talk};
use hq_talk::front::Summary;
use hq_talk::session::{Came, Job, News, Stopped, Who};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::WsState;
use crate::error::ApiError;
use crate::ws::{Standing, TalkPart, add_to_handed, hand_from_talk, standing, take_back_handed};
use cloud::Door;

const MOST_LINES: usize = 200;
const LINE_CHARS: usize = 4_000;
const LOOK_CHARS: usize = 200;
/// Notes read for one look, and how much of each.
const NOTES_READ: usize = 2;
const NOTE_CHARS: usize = 900;
/// Lines of the talk that go with work, newest last.
const LINES_BEFORE: usize = 24;
/// What HQ wrote, as much as is worth telling aloud.
const NEWS_CHARS: usize = 3_000;
const LONGEST_WAIT: Duration = Duration::from_secs(25);
const LOOK_AGAIN: Duration = Duration::from_millis(700);
/// The latest messages of the main chat the front voice knows.
const CHAT_KNOWN: i64 = 4;
const CHAT_CHARS: usize = 280;
const LIST_KNOWN: usize = 5;
/// The words a job is called by.
const JOB_CHARS: usize = 140;

fn cut(text: &str, chars: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= chars {
        return flat;
    }
    let mut short: String = flat.chars().take(chars).collect();
    short.push_str("...");
    short
}

fn the_talk(state: &WsState, id: &str) -> Result<Talk, ApiError> {
    state
        .db
        .with_conn(|c| talks::get(c, id))?
        .ok_or_else(ApiError::not_found)
}

/// A talk that is still going on.
fn going_on(state: &WsState, id: &str) -> Result<Talk, ApiError> {
    let talk = the_talk(state, id)?;
    if talk.ended_at.is_some() {
        return Err(ApiError::Conflict("that talk is over".into()));
    }
    Ok(talk)
}

/// `POST /api/talk`: a new talk, with what the front voice should know from the start.
pub(crate) async fn start_handler(
    State(state): State<Arc<WsState>>,
) -> Result<impl IntoResponse, ApiError> {
    let (id, known) = start(&state, None)?;
    Ok(Json(json!({ "id": id, "known": known })))
}

/// Opens the record of a new talk. Gives its id and what the front voice should know. `door` is
/// set when a provider's model is the front voice, and then holds back what may not go there.
fn start(state: &WsState, door: Option<&Door>) -> Result<(String, String), ApiError> {
    close_left_open(state);
    let now = Utc::now();
    let id = uuid::Uuid::new_v4().simple().to_string();
    state
        .db
        .with_conn(|c| talks::start(c, &id, now.timestamp()))?;
    let known = known(state, now, door);
    Ok((id, known))
}

/// Talks whose computer went away before the end still get their card, and one nobody spoke in
/// goes. There is one owner, so a new talk means any other is over.
fn close_left_open(state: &WsState) {
    let open = state.db.with_conn(talks::open).unwrap_or_default();
    for talk in open {
        if let Err(e) = close(state, &talk, &Summary::default()) {
            tracing::warn!(talk = talk.id, "an unfinished talk was not closed: {e:?}");
        }
    }
}

/// What the front voice knows before anybody has spoken. Titles and short lines only.
fn known(state: &WsState, now: DateTime<Utc>, door: Option<&Door>) -> String {
    let local = hq_db::owner_clock::local(&state.db, now);
    let mut out = vec![format!("It is {}.", local.format("%A %-d %B %Y, %H:%M"))];
    let name = state
        .hq_config
        .as_ref()
        .and_then(|c| c.intake.owner_names.first().cloned());
    if let Some(name) = name {
        out.push(format!("They are called {name}."));
    }
    let today = local.date_naive();
    let read = state.db.with_conn(|c| {
        let mut out = Vec::new();
        for (day, called) in [
            (today, "today"),
            (today + chrono::Duration::days(1), "tomorrow"),
        ] {
            let from = local
                .timezone()
                .with_ymd_and_hms(day.year(), day.month(), day.day(), 0, 0, 0)
                .single()
                .map_or(now.timestamp(), |t| t.timestamp());
            let to = from + 24 * 60 * 60;
            // What is left of today, and all of tomorrow.
            let events = hq_db::calendar::between(c, from.max(now.timestamp()), to)?;
            let lines: Vec<String> = events
                .iter()
                .filter(|e| e.starts_at < to)
                .take(LIST_KNOWN)
                .map(|e| {
                    let at = DateTime::from_timestamp(e.starts_at, 0).map(|t| {
                        t.with_timezone(&local.timezone())
                            .format("%H:%M")
                            .to_string()
                    });
                    match at.filter(|_| !e.all_day) {
                        Some(at) => format!("{at} {}", cut(&e.title, 80)),
                        None => cut(&e.title, 80),
                    }
                })
                .collect();
            if !lines.is_empty() {
                out.push(format!("In the calendar {called}: {}.", lines.join("; ")));
            }
        }
        let due = hq_db::tasks::owner_due(
            c,
            today - chrono::Duration::days(14),
            today + chrono::Duration::days(1),
            LIST_KNOWN,
        )?;
        if !due.is_empty() {
            let due: Vec<String> = due.iter().map(|t| cut(&t.title, 80)).collect();
            out.push(format!("Their tasks due by tomorrow: {}.", due.join("; ")));
        }
        let main = hq_db::chat::main_thread(c)?.thread_id;
        if door.is_none_or(|d| d.repeats() && !hq_db::chat::thread_is_private(c, &main)) {
            let latest = hq_db::chat::get_messages_page(c, &main, CHAT_KNOWN, None)?;
            let latest: Vec<String> = latest.iter().filter_map(chat_line).collect();
            if !latest.is_empty() {
                out.push(format!("Last in the written chat:\n{}", latest.join("\n")));
            }
        }
        Ok(out)
    });
    match read {
        Ok(more) => out.extend(more),
        Err(e) => tracing::warn!("talk: could not read what is on: {e:#}"),
    }
    if crate::ws::anything_waits(&state.db) {
        out.push("Something in HQ waits for their tap.".into());
    }
    out.join("\n")
}

/// A line of the main chat the front voice may repeat: nothing off the record, and no reply that
/// read something from outside.
fn chat_line(m: &StoredMessage) -> Option<String> {
    if m.marks.off_record || m.is_notice() {
        return None;
    }
    let who = match m.message.role.as_str() {
        "user" if hq_agent::fold::outside_place(m.meta.as_ref()).is_none() => "They",
        "assistant" if hq_agent::fold::reply_taint(m) == hq_agent::fold::ReplyTaint::Clean => "HQ",
        _ => return None,
    };
    let text = chat_snippet::readable(&m.message.content);
    Some(format!("{who}: {}", cut(&text, CHAT_CHARS)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Lines {
    lines: Vec<hq_talk::session::Line>,
}

/// `POST /api/talk/{id}/lines`: saves lines. Sent again, a line changes nothing.
pub(crate) async fn lines_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(sent): Json<Lines>,
) -> Result<impl IntoResponse, ApiError> {
    keep(&state, &id, &sent.lines)?;
    Ok(StatusCode::NO_CONTENT)
}

fn keep(state: &WsState, id: &str, lines: &[hq_talk::session::Line]) -> Result<(), ApiError> {
    going_on(state, id)?;
    let too_long = |l: &hq_talk::session::Line| l.text.chars().count() > LINE_CHARS;
    if lines.len() > MOST_LINES || lines.iter().any(too_long) {
        return Err(ApiError::bad_request("too much at once"));
    }
    state.db.with_conn(|c| {
        for line in lines {
            let line = Line {
                n: line.n as i64,
                who: match line.who {
                    Who::Owner => talks::OWNER,
                    Who::Hq => talks::HQ,
                }
                .into(),
                text: line.text.trim().to_string(),
                at_ms: line.at_ms as i64,
            };
            talks::keep(c, id, &line)?;
        }
        Ok(())
    })?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Look {
    words: String,
}

/// `POST /api/talk/{id}/look`: what HQ has about some words, to answer from. Changes nothing.
pub(crate) async fn look_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(look): Json<Look>,
) -> Result<impl IntoResponse, ApiError> {
    let found = look_for(&state, &id, &look.words, None).await?;
    Ok(Json(json!({ "found": found })))
}

async fn look_for(
    state: &WsState,
    id: &str,
    words: &str,
    door: Option<&Door>,
) -> Result<String, ApiError> {
    going_on(state, id)?;
    let words: String = words.trim().chars().take(LOOK_CHARS).collect();
    if words.is_empty() {
        return Err(ApiError::bad_request("no words to look for"));
    }
    let registry = state
        .registry()
        .ok_or_else(|| ApiError::Unavailable("HQ's tools are not up yet".into()))?;
    let find = registry
        .get("find")
        .ok_or_else(|| ApiError::Unavailable("HQ cannot look things up here".into()))?;
    let mut hits = find.execute(json!({ "query": words, "limit": 8 })).await?;
    if let Some(door) = door {
        hits = door.hits(hits)?;
    }
    let (found, outside) = tell_hits(state, &hits, &words, door.is_some());
    if outside {
        state.db.with_conn(|c| talks::read_outside(c, id))?;
    }
    Ok(found)
}

/// The hits as plain lines, with the passage of the best notes that is about the words. Also
/// whether any of it was not written by the owner or HQ. With `leaves`, it goes to a provider, and
/// notes marked private are left out, as they are when the chat looks something up by itself.
fn tell_hits(state: &WsState, hits: &Value, words: &str, leaves: bool) -> (String, bool) {
    let mut out = Vec::new();
    let mut outside = false;
    let mut notes = 0;
    for hit in hits["hits"].as_array().into_iter().flatten() {
        let word = |key: &str| hit[key].as_str().unwrap_or_default();
        let when = match word("when") {
            "" => String::new(),
            day => format!(", {day}"),
        };
        if word("kind") == "note" {
            let path = word("path");
            if leaves && !is_open(state, path) {
                continue;
            }
            let name = path
                .rsplit('/')
                .next()
                .unwrap_or(path)
                .trim_end_matches(".md");
            let passage = (notes < NOTES_READ)
                .then(|| read_note(state, path, words))
                .flatten();
            let text = match passage {
                Some((text, internal)) => {
                    notes += 1;
                    outside |= !internal;
                    text
                }
                None => {
                    outside = true;
                    word("text").to_string()
                }
            };
            out.push(format!("Note \"{name}\"{when}: {text}"));
            continue;
        }
        let title = [word("title"), word("name"), word("topic")]
            .into_iter()
            .find(|t| !t.is_empty())
            .unwrap_or_default();
        let status = match word("status") {
            "" => String::new(),
            status => format!(" ({})", status.replace('_', " ")),
        };
        let text = [title, word("text")]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(": ");
        if !text.is_empty() {
            out.push(format!("From a {}{when}: {text}{status}", word("kind")));
        }
    }
    (out.join("\n"), outside)
}

/// Whether a note can be read and is not marked private.
fn is_open(state: &WsState, path: &str) -> bool {
    plain(path)
        && std::fs::read_to_string(state.vault_path.join(path))
            .is_ok_and(|raw| !hq_db::note_changes::is_private(&raw))
}

/// A path that stays inside the vault.
fn plain(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// The passage of a note that is about `words`, and whether the owner or HQ wrote all of it.
fn read_note(state: &WsState, path: &str, words: &str) -> Option<(String, bool)> {
    if !plain(path) {
        return None;
    }
    let raw = std::fs::read_to_string(state.vault_path.join(path)).ok()?;
    let internal = state
        .db
        .with_conn(|c| {
            Ok(hq_db::provenance::only_the_owners_words(c, path, &raw)?
                || hq_db::provenance::only_internal_sources(c, path, &raw)?)
        })
        .unwrap_or(false);
    let text = chat_snippet::readable(hq_core::frontmatter_utils::strip_frontmatter(&raw));
    Some((chat_snippet::excerpt(&text, words, NOTE_CHARS).0, internal))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Hand {
    line: i64,
}

/// `POST /api/talk/{id}/hand`: gives HQ the work asked for in a line of the owner's.
pub(crate) async fn hand_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(hand): Json<Hand>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(json!(hand_line(&state, &id, hand.line).await?)))
}

async fn hand_line(state: &Arc<WsState>, id: &str, line: i64) -> Result<Job, ApiError> {
    let talk = going_on(state, id)?;
    let lines = state.db.with_conn(|c| talks::lines(c, id))?;
    let Some(at) = lines
        .iter()
        .position(|l| l.n == line && l.who == talks::OWNER)
    else {
        return Err(ApiError::bad_request("that is not a line of the owner's"));
    };
    let words = lines[at].text.clone();
    let part = TalkPart {
        id: id.to_string(),
        before: before(&talk, &lines[..at]),
        plan: plans::for_work(state, &talk),
    };
    let message = hand_from_talk(state, words.clone(), line, part)
        .await
        .ok_or_else(|| ApiError::Unavailable("HQ has too much on to take that now".into()))?;
    state
        .db
        .with_conn(|c| talks::add_job(c, id, line, &message))?;
    Ok(Job {
        id: line.to_string(),
        words: cut(&words, JOB_CHARS),
    })
}

/// The talk before a line. What HQ said is left out from where it may repeat something from
/// outside, so nothing somebody else wrote travels into the main chat as talk.
fn before(talk: &Talk, lines: &[Line]) -> String {
    let skip = lines.len().saturating_sub(LINES_BEFORE);
    lines[skip..]
        .iter()
        .map(|l| {
            if l.who == talks::OWNER {
                format!("Owner: {}", l.text)
            } else if l.text.contains(hq_talk::cards::QUESTION_OPENS) {
                // Whatever the question holds came from the chat that asked it, not from this talk.
                "HQ: (read out a question that was waiting)".into()
            } else if talk.outside_from.is_some_and(|from| l.n >= from) {
                "HQ: (answered from something it had looked up)".into()
            } else {
                format!("HQ: {}", l.text)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Change {
    job: String,
    line: i64,
}

/// `POST /api/talk/{id}/change`: gives handed work the correction said in a line of the owner's.
pub(crate) async fn change_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(change): Json<Change>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(json!(
        change_job(&state, &id, &change.job, change.line).await?
    )))
}

/// The work a talk calls `job`: the line it was handed over in, and the message it became.
fn handed_job(state: &WsState, id: &str, job: &str) -> Result<Option<talks::Job>, ApiError> {
    let jobs = state.db.with_conn(|c| talks::jobs(c, id))?;
    Ok(jobs.into_iter().find(|j| j.line.to_string() == job))
}

async fn change_job(state: &Arc<WsState>, id: &str, job: &str, line: i64) -> Result<Job, ApiError> {
    let talk = going_on(state, id)?;
    let lines = state.db.with_conn(|c| talks::lines(c, id))?;
    let Some(at) = lines
        .iter()
        .position(|l| l.n == line && l.who == talks::OWNER)
    else {
        return Err(ApiError::bad_request("that is not a line of the owner's"));
    };
    if let Some(work) = handed_job(state, id, job)? {
        let part = TalkPart {
            id: id.to_string(),
            before: before(&talk, &lines[..at]),
            plan: None,
        };
        let words = lines[at].text.clone();
        let added = add_to_handed(state, &work.message_id, words, line, part)
            .await
            .map_err(|e| {
                tracing::warn!("talk: a correction was not passed on: {e:#}");
                ApiError::Unavailable("HQ could not pass that on".into())
            })?;
        if added {
            return Ok(Job {
                id: job.to_string(),
                words: cut(&work.words, JOB_CHARS),
            });
        }
    }
    // It is over, so what they said is work of its own.
    hand_line(state, id, line).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Stop {
    job: String,
}

/// `POST /api/talk/{id}/stop`: stops work handed over in this talk.
pub(crate) async fn stop_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(stop): Json<Stop>,
) -> Result<impl IntoResponse, ApiError> {
    let how = stop_job(&state, &id, &stop.job).await?;
    Ok(Json(json!({ "stopped": how })))
}

async fn stop_job(state: &Arc<WsState>, id: &str, job: &str) -> Result<Stopped, ApiError> {
    going_on(state, id)?;
    let Some(work) = handed_job(state, id, job)? else {
        return Ok(Stopped::Over);
    };
    let how = take_back_handed(state, &work.message_id)
        .await
        .map_err(|e| {
            tracing::warn!("talk: work was not stopped: {e:#}");
            ApiError::Unavailable("HQ could not stop that".into())
        })?;
    // Off the talk, so it is neither told as finished nor listed on the card.
    if matches!(how, Stopped::Stopped | Stopped::CardLeft) {
        state.db.with_conn(|c| talks::drop_job(c, id, work.line))?;
    }
    Ok(how)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Told {
    job: String,
    came: Came,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AskNews {
    /// What the last answer brought, now that it has arrived.
    #[serde(default)]
    told: Vec<Told>,
    #[serde(default)]
    wait_secs: u64,
}

fn word(came: Came) -> &'static str {
    match came {
        Came::Done => "done",
        Came::Failed => "failed",
        Came::NeedsTap => "needs_tap",
    }
}

/// `POST /api/talk/{id}/news`: what has come of handed work and was not told yet. Waits for it.
pub(crate) async fn news_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(ask): Json<AskNews>,
) -> Result<impl IntoResponse, ApiError> {
    let wait = Duration::from_secs(ask.wait_secs);
    let news = wait_for_news(&state, &id, &ask.told, wait).await?;
    Ok(Json(json!({ "news": news })))
}

/// Notes what has arrived and waits for the next, for `wait` at most.
async fn wait_for_news(
    state: &WsState,
    id: &str,
    arrived: &[Told],
    wait: Duration,
) -> Result<Vec<News>, ApiError> {
    going_on(state, id)?;
    state.db.with_conn(|c| {
        for told in arrived {
            if let Ok(line) = told.job.parse() {
                talks::told(c, id, line, word(told.came))?;
            }
        }
        Ok(())
    })?;
    let until = tokio::time::Instant::now() + wait.min(LONGEST_WAIT);
    loop {
        let news = news_now(state, id).await?;
        if !news.is_empty() || tokio::time::Instant::now() >= until {
            return Ok(news);
        }
        tokio::time::sleep(LOOK_AGAIN).await;
    }
}

async fn news_now(state: &WsState, id: &str) -> Result<Vec<News>, ApiError> {
    let jobs = state.db.with_conn(|c| talks::jobs(c, id))?;
    let mut out = Vec::new();
    for job in jobs {
        let told = job.told.as_deref();
        if matches!(told, Some("done" | "failed")) {
            continue;
        }
        let (came, text, outside) = match standing(state, &job.message_id).await {
            Standing::Working | Standing::Dropped => continue,
            Standing::NeedsTap => (Came::NeedsTap, String::new(), false),
            Standing::Done { text, outside } => (Came::Done, text, outside),
            Standing::Failed(text) => (Came::Failed, text, true),
        };
        if told == Some(word(came)) {
            continue;
        }
        if outside {
            state.db.with_conn(|c| talks::read_outside(c, id))?;
        }
        out.push(News {
            job: job.line.to_string(),
            came,
            words: cut(&job.words, JOB_CHARS),
            text: cut(&chat_snippet::readable(&text), NEWS_CHARS),
        });
    }
    Ok(out)
}

/// `POST /api/talk/{id}/end`: closes the record and leaves the card in the main chat.
pub(crate) async fn end_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(summary): Json<Summary>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(json!({ "message_id": end(&state, &id, &summary)? })))
}

/// Closes the record. Asked again, it gives the card that is there.
fn end(state: &WsState, id: &str, summary: &Summary) -> Result<Option<String>, ApiError> {
    let talk = the_talk(state, id)?;
    match talk.message_id.clone() {
        Some(card) => Ok(Some(card)),
        None => close(state, &talk, summary),
    }
}

/// Ends a talk and writes its card. A talk in which nobody was heard leaves nothing.
fn close(state: &WsState, talk: &Talk, summary: &Summary) -> Result<Option<String>, ApiError> {
    let lines = state.db.with_conn(|c| talks::lines(c, &talk.id))?;
    if !lines.iter().any(|l| l.who == talks::OWNER) {
        state.db.with_conn(|c| talks::forget(c, &talk.id))?;
        return Ok(None);
    }
    if !state
        .db
        .with_conn(|c| talks::end(c, &talk.id, Utc::now().timestamp()))?
    {
        return Ok(None);
    }
    let jobs: Vec<String> = state
        .db
        .with_conn(|c| talks::jobs(c, &talk.id))?
        .into_iter()
        .map(|j| cut(&j.words, JOB_CHARS))
        .collect();
    // To the last word, not to the moment the computer gave up.
    let ms = lines.iter().map(|l| l.at_ms).max().unwrap_or_default();
    let main = state
        .db
        .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))?;
    let plan = plans::of(talk);
    let note = plan
        .as_ref()
        .and_then(|plan| plans::write_note(state, talk, plan));
    let (steps, summary) = match &plan {
        Some(plan) => (plan.steps.as_slice(), &plans::on_card(plan)),
        None => (&[][..], summary),
    };
    let mut meta = json!({
        crate::ws::TALK_KEY: {
            "id": talk.id,
            "seconds": ms / 1000,
            "decided": summary.decided,
            "doing": jobs,
            "open": summary.open,
        }
    });
    if let Some(note) = &note {
        meta[crate::ws::TALK_KEY]["plan"] = json!(note);
    }
    // A small model wrote the summary. Where it had read something from outside, so has the card.
    meta[hq_agent::fold::REPLY_TAINT_KEY] = match talk.outside_from {
        Some(_) => json!("a live talk"),
        None => Value::Null,
    };
    let mut text = card(
        ms,
        plan.as_ref().map(|p| p.about.as_str()),
        &[
            ("Decided", &summary.decided),
            ("Steps", steps),
            ("Doing", &jobs),
            ("Still open", &summary.open),
        ],
    );
    if let Some(note) = &note {
        text.push_str(&format!("\n\nThe whole plan: `{note}`"));
    }
    let message = crate::ws::post_assistant_message(state, &main, &text, &meta);
    if let Some(message) = &message {
        state
            .db
            .with_conn(|c| talks::set_card(c, &talk.id, message))?;
    }
    Ok(message)
}

/// The card in words, for every app and for HQ's own memory of the chat.
fn card(ms: i64, planned: Option<&str>, parts: &[(&str, &[String])]) -> String {
    let minutes = (ms as f64 / 60_000.0).round() as i64;
    let long = match minutes {
        0 => "less than a minute".to_string(),
        1 => "a minute".to_string(),
        n => format!("{n} minutes"),
    };
    let mut out = match planned {
        Some("") => format!("**We planned for {long}.**"),
        Some(about) => format!("**We planned for {long}: {}.**", cut(about, 80)),
        None => format!("**We talked for {long}.**"),
    };
    for (title, points) in parts {
        if !points.is_empty() {
            out.push_str(&format!("\n\n{title}\n"));
            for point in *points {
                out.push_str(&format!("\n- {}", cut(point, 200)));
            }
        }
    }
    out
}

/// `GET /api/talk/{id}`: the words of a talk.
pub(crate) async fn read_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let talk = the_talk(&state, &id)?;
    let lines = state.db.with_conn(|c| talks::lines(c, &id))?;
    Ok(Json(json!({
        "id": talk.id,
        "started_at": talk.started_at,
        "ended_at": talk.ended_at,
        "lines": lines,
    })))
}

/// `DELETE /api/talk/{id}`: forgets the words of a talk. The card stays, as the owner's chat.
pub(crate) async fn forget_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    if !state.db.with_conn(|c| talks::forget(c, &id))? {
        return Err(ApiError::not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests;
