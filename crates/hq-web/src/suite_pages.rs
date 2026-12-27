//! `/api/suite/pages` and `/api/suite/page`: a deck, document or sheet note as the pages a person
//! would see, drawn locally by the engine that writes the PDF (`hq_suite_adapter::look`, the same
//! pictures `office_export png` saves), and a canvas note as its boards (`hq_tools_canvas`). The apps show them beside the note's own view, so the
//! owner sees what HQ made without opening Word, Excel or PowerPoint.
//!
//! One render makes every page, so the pages of the last few notes are kept for a few minutes,
//! keyed by the note's size and time stamp: turning pages costs nothing and an edit shows at once.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use axum::extract::{Query, State};
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use hq_suite_adapter::look::{self, Looked};
use serde::Deserialize;
use tokio::sync::Semaphore;

use crate::WsState;
use crate::error::ApiError;

/// Pages drawn for one note, as `office_export png` draws them.
const MAX_PAGES: usize = 12;
/// Notes whose pages are kept at once.
const KEEP: usize = 3;
/// How long a kept render is trusted when the note has not changed.
const FRESH: Duration = Duration::from_secs(600);

/// One render at a time: drawing pages is heavy on a phone, and a second caller for the same
/// note finds the first one's result waiting in the cache.
static SLOT: Semaphore = Semaphore::const_new(1);

type Stamp = (PathBuf, Option<SystemTime>, u64);

struct Kept {
    stamp: Stamp,
    at: Instant,
    looked: Arc<Looked>,
}

static CACHE: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

pub(crate) fn routes() -> Router<Arc<WsState>> {
    Router::new()
        .route("/api/suite/pages", get(pages_handler))
        .route("/api/suite/page", get(page_handler))
        .route("/api/suite/mesh", get(mesh_handler))
}

#[derive(Deserialize)]
pub(crate) struct PagesQuery {
    path: String,
    /// Which page, counted from 1.
    n: Option<usize>,
}

fn kept(stamp: &Stamp) -> Option<Arc<Looked>> {
    let mut cache = CACHE.lock().ok()?;
    cache.retain(|k| k.at.elapsed() < FRESH);
    cache
        .iter()
        .find(|k| &k.stamp == stamp)
        .map(|k| k.looked.clone())
}

fn keep(stamp: Stamp, looked: Arc<Looked>) {
    let Ok(mut cache) = CACHE.lock() else { return };
    cache.retain(|k| k.stamp.0 != stamp.0);
    if cache.len() >= KEEP {
        cache.remove(0);
    }
    cache.push(Kept {
        stamp,
        at: Instant::now(),
        looked,
    });
}

/// The note at `rel` on disk and its metadata, when the caller may read it.
fn note_at(state: &WsState, rel: &str) -> Result<(PathBuf, std::fs::Metadata), ApiError> {
    let plain = !rel.is_empty()
        && rel.ends_with(".md")
        && !rel.starts_with('/')
        && !rel.split('/').any(|part| part == "..");
    if !plain || !state.path_allowed(rel) {
        return Err(ApiError::not_found());
    }
    let abs = state.vault_path.join(rel);
    let meta = std::fs::metadata(&abs).map_err(|_| ApiError::not_found())?;
    if !meta.is_file() {
        return Err(ApiError::not_found());
    }
    Ok((abs, meta))
}

/// The pages of the note at `rel`, from the cache when the note is unchanged.
async fn looked_at(state: &WsState, rel: &str) -> Result<Arc<Looked>, ApiError> {
    let (abs, meta) = note_at(state, rel)?;
    let stamp: Stamp = (abs, meta.modified().ok(), meta.len());
    if let Some(hit) = kept(&stamp) {
        return Ok(hit);
    }
    let _turn = SLOT.acquire().await.map_err(ApiError::internal)?;
    // Another caller may have drawn it while this one waited for its turn.
    if let Some(hit) = kept(&stamp) {
        return Ok(hit);
    }
    let (vault, rel) = (state.vault_path.clone(), rel.to_string());
    let looked = tokio::task::spawn_blocking(move || draw(&vault, &rel))
        .await
        .map_err(ApiError::internal)?
        .map_err(|e| ApiError::unprocessable(format!("{e:#}")))?;
    let looked = Arc::new(looked);
    keep(stamp, looked.clone());
    Ok(looked)
}

/// The pictures of a note: a canvas note's boards, anything else as it would print.
fn draw(vault: &std::path::Path, rel: &str) -> anyhow::Result<Looked> {
    let text = std::fs::read_to_string(vault.join(rel))?;
    if !hq_tools_canvas::is_canvas(&text) {
        return look::render(vault, rel, MAX_PAGES);
    }
    let pages = hq_tools_canvas::pages(vault, rel, MAX_PAGES)?;
    Ok(Looked {
        kind: "canvas".into(),
        images: pages.images,
        pages: pages.boards,
        warnings: pages.findings,
    })
}

/// How many pages the note has, what kind it is and what the layout measured.
pub(crate) async fn pages_handler(
    State(state): State<Arc<WsState>>,
    Query(q): Query<PagesQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let looked = looked_at(&state, &q.path).await?;
    let models = if looked.kind == "canvas" {
        let (vault, rel) = (state.vault_path.clone(), q.path.clone());
        tokio::task::spawn_blocking(move || hq_tools_canvas::model_pages(&vault, &rel))
            .await
            .map_err(ApiError::internal)?
            .map_err(|e| ApiError::unprocessable(format!("{e:#}")))?
    } else {
        Vec::new()
    };
    Ok(Json(serde_json::json!({
        "kind": looked.kind,
        "pages": looked.pages,
        "shown": looked.images.len(),
        "warnings": looked.warnings,
        "models": models,
    })))
}

/// The triangles of the 3D model on one page, which the app turns on its own graphics chip.
pub(crate) async fn mesh_handler(
    State(state): State<Arc<WsState>>,
    Query(q): Query<PagesQuery>,
) -> Result<impl IntoResponse, ApiError> {
    note_at(&state, &q.path)?;
    let (vault, rel, n) = (state.vault_path.clone(), q.path, q.n.unwrap_or(1));
    let mesh = tokio::task::spawn_blocking(move || hq_tools_canvas::mesh(&vault, &rel, n))
        .await
        .map_err(ApiError::internal)?
        .map_err(|e| ApiError::unprocessable(format!("{e:#}")))?
        .ok_or_else(ApiError::not_found)?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CACHE_CONTROL, "private, no-cache"),
        ],
        mesh,
    ))
}

/// One page as a PNG.
pub(crate) async fn page_handler(
    State(state): State<Arc<WsState>>,
    Query(q): Query<PagesQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let looked = looked_at(&state, &q.path).await?;
    let n = q.n.unwrap_or(1);
    let png = n
        .checked_sub(1)
        .and_then(|i| looked.images.get(i))
        .ok_or_else(ApiError::not_found)?
        .clone();
    Ok((
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "private, no-cache"),
        ],
        png,
    ))
}
