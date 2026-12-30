//! The plan of a talk on HQ's side: its notes while the talk goes on, the vault note they are kept
//! in, and finding one of an earlier talk to go on with.
//!
//! The note is written when work is handed over and when the talk ends. It belongs to the owner
//! from then on: one that was changed since is read as it is now, and never written over.

use super::cloud::Door;
use super::{cut, going_on, is_open};
use crate::WsState;
use crate::error::ApiError;
use crate::ws::PlanPart;
use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use hq_core::frontmatter_utils::strip_frontmatter;
use hq_db::note_changes::{self, Kind, New};
use hq_db::provenance::{self, Attribution, SourceKind};
use hq_db::talks::{self, Talk};
use hq_talk::front::Summary;
use hq_talk::plan::Plan;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

const FOLDER: &str = "Notebooks/Plans";
const WRITER: &str = "live talk";
/// Earlier plans looked through.
const LOOKED_THROUGH: usize = 30;
const POINTS_ON_CARD: usize = 6;
/// Notes of one name on one day.
const SAME_NAME: usize = 50;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Noted {
    plan: Plan,
}

/// `POST /api/talk/{id}/plan`: keeps the notes of the plan as they are now.
pub(crate) async fn plan_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(noted): Json<Noted>,
) -> Result<impl IntoResponse, ApiError> {
    keep_plan(&state, &id, &noted.plan)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) fn keep_plan(state: &WsState, id: &str, plan: &Plan) -> Result<(), ApiError> {
    going_on(state, id)?;
    if !plan.fits() {
        return Err(ApiError::bad_request("too much for the notes of a plan"));
    }
    let plan = serde_json::to_string(plan).map_err(anyhow::Error::from)?;
    state.db.with_conn(|c| talks::set_plan(c, id, &plan))?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Which {
    words: String,
}

/// `POST /api/talk/{id}/earlier`: the plan of an earlier talk that the words are about, or the
/// latest. This talk goes on in it.
pub(crate) async fn earlier_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(which): Json<Which>,
) -> Result<impl IntoResponse, ApiError> {
    let plan = earlier_plan(&state, &id, &which.words, None)?;
    Ok(Json(json!({ "plan": plan })))
}

pub(super) fn earlier_plan(
    state: &WsState,
    id: &str,
    words: &str,
    door: Option<&Door>,
) -> Result<Option<Plan>, ApiError> {
    going_on(state, id)?;
    let all = state
        .db
        .with_conn(|c| talks::with_plans(c, LOOKED_THROUGH))?;
    let said = words_of(words);
    let mut best: Option<(usize, Talk, Plan, String)> = None;
    for talk in all.into_iter().filter(|t| t.id != id) {
        let Some(path) = talk.plan_note.clone() else {
            continue;
        };
        // Its note went to the bin, or may not go to the model that answers.
        if !state.vault_path.join(&path).is_file()
            || door.is_some_and(|d| !is_open(state, &path) || !d.allows(&path))
        {
            continue;
        }
        let Some(plan) = of(&talk) else { continue };
        let same = words_of(&plan.about)
            .iter()
            .filter(|w| said.contains(w))
            .count();
        if best.as_ref().is_none_or(|(most, ..)| same > *most) {
            best = Some((same, talk, plan, path));
        }
    }
    let Some((_, talk, kept, path)) = best else {
        return Ok(None);
    };
    let raw = std::fs::read_to_string(state.vault_path.join(&path)).map_err(anyhow::Error::from)?;
    let hash = hash_of(&raw);
    let as_written = talk.plan_hash.as_deref() == Some(hash.as_str());
    let (plan, whole) = if as_written {
        (kept, true)
    } else {
        let page = body(&raw);
        let plan = Plan::from_markdown(&kept.about, page);
        let whole = plan.as_markdown().trim() == page;
        (plan, whole)
    };
    let internal = state
        .db
        .with_conn(|c| {
            Ok(provenance::only_the_owners_words(c, &path, &raw)?
                || provenance::only_internal_sources(c, &path, &raw)?)
        })
        .unwrap_or(false);
    let json = serde_json::to_string(&plan).map_err(anyhow::Error::from)?;
    state.db.with_conn(|c| {
        if !internal {
            talks::read_outside(c, id)?;
        }
        // A page that holds more than the notes do stays as it is, and this talk writes its own.
        if whole {
            talks::set_plan_note(c, id, &path, &hash)?;
        }
        talks::set_plan(c, id, &json)
    })?;
    Ok(Some(plan).filter(|p| !p.is_empty()))
}

/// Words that could name a plan.
fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 3 && !matches!(*w, "plan" | "with" | "that" | "carry"))
        .map(str::to_string)
        .collect()
}

/// The notes of a talk's plan, when it has one worth keeping.
pub(super) fn of(talk: &Talk) -> Option<Plan> {
    let plan: Plan = serde_json::from_str(talk.plan.as_deref()?).ok()?;
    (!plan.is_empty()).then_some(plan)
}

/// The plan as it goes with work handed over in the talk.
pub(super) fn for_work(state: &WsState, talk: &Talk) -> Option<PlanPart> {
    let plan = of(talk)?;
    Some(PlanPart {
        notes: plan.as_lines(),
        note: write_note(state, talk, &plan),
        outside: talk.outside_from.is_some(),
    })
}

/// What the card in the chat says of it.
pub(super) fn on_card(plan: &Plan) -> Summary {
    let some = |points: &[String]| points.iter().take(POINTS_ON_CARD).cloned().collect();
    Summary {
        decided: some(&plan.decided),
        open: some(&plan.open),
    }
}

/// Writes the plan into its note and gives the path. A failure is logged: the notes are still in
/// the talk.
pub(super) fn write_note(state: &WsState, talk: &Talk, plan: &Plan) -> Option<String> {
    match try_write_note(state, talk, plan) {
        Ok(path) => Some(path),
        Err(e) => {
            tracing::warn!("the plan of a talk was not written into the vault: {e:#}");
            None
        }
    }
}

fn try_write_note(state: &WsState, talk: &Talk, plan: &Plan) -> anyhow::Result<String> {
    let title = title(plan);
    let day = hq_db::owner_clock::local(
        &state.db,
        chrono::DateTime::from_timestamp(talk.started_at, 0).unwrap_or_default(),
    )
    .format("%Y-%m-%d")
    .to_string();
    let page = plan.as_markdown();
    let raw = format!("---\ntitle: \"{title}\"\ntype: plan\ncreated: {day}\n---\n\n{page}");
    // Read afresh: work handed over a moment ago may have written it.
    let now = state.db.with_conn(|c| talks::get(c, &talk.id))?;
    if let Some((path, written)) = now.and_then(|t| t.plan_note.zip(t.plan_hash)) {
        let _held = hq_vault::note_lock::lock_note(&path);
        let there = std::fs::read_to_string(state.vault_path.join(&path));
        if let Ok(there) = there
            && hash_of(&there) == written
        {
            if body(&there) != page.trim() {
                // Its head may have got a pin or a link id since.
                let head = there.strip_suffix(strip_frontmatter(&there)).unwrap_or("");
                put(state, talk, &path, &format!("{head}{page}"))?;
            }
            return Ok(path);
        }
    }
    std::fs::create_dir_all(state.vault_path.join(FOLDER))?;
    for n in 1..=SAME_NAME {
        let path = match n {
            1 => format!("{FOLDER}/{title} {day}.md"),
            n => format!("{FOLDER}/{title} {day} {n}.md"),
        };
        let _held = hq_vault::note_lock::lock_note(&path);
        if !state.vault_path.join(&path).exists() {
            put(state, talk, &path, &raw)?;
            return Ok(path);
        }
    }
    anyhow::bail!("there are too many plans of that name")
}

fn body(raw: &str) -> &str {
    strip_frontmatter(raw).trim()
}

/// Of the text alone: a pin or a link id in the head of a note is no work on the plan.
fn hash_of(raw: &str) -> String {
    hq_db::search::content_hash(body(raw))
}

/// A name every file system takes.
fn title(plan: &Plan) -> String {
    let plain: String = plan
        .about
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '\'') {
                c
            } else {
                ' '
            }
        })
        .collect();
    match cut(&plain, 60) {
        none if none.is_empty() => "Plan".into(),
        title => title.trim_end_matches('.').to_string(),
    }
}

/// Writes the note, says who wrote it, keeps the version and puts it into search.
fn put(state: &WsState, talk: &Talk, path: &str, raw: &str) -> anyhow::Result<()> {
    let hash = hq_db::search::content_hash(raw);
    hq_vault::notes::write_atomic(&state.vault_path.join(path), raw.as_bytes())?;
    let who = Attribution {
        actor_id: Some(WRITER),
        // Reading it later counts as reading outside text when the talk had read some.
        source_kind: Some(match talk.outside_from {
            Some(_) => SourceKind::Imported,
            None => SourceKind::Agent,
        }),
        ..Attribution::default()
    };
    state.db.with_conn(|c| {
        talks::set_plan_note(c, &talk.id, path, &hash_of(raw))?;
        provenance::record(c, path, &hash, &who)?;
        provenance::clear_deleted(c, path)?;
        note_changes::record(
            c,
            Kind::Written,
            &New {
                path,
                actor: Some(WRITER),
                hash: Some(&hash),
                reason: Some("the plan made in a talk"),
                ..Default::default()
            },
        )?;
        hq_db::note_versions::record(c, path, raw, &who, None)?;
        hq_db::search::reconcile_path(c, &state.vault_path, path)?;
        Ok(())
    })
}

#[cfg(test)]
#[path = "plans_tests.rs"]
mod tests;
