//! `GET /api/shelf`: the files and links from the owner's chats, in one place. A view over the
//! messages (`hq_db::chat_shelf`), split by who made it: files the owner shared, files HQ made,
//! links from either side, and messages the owner starred ("Saved"). Each item names its chat and message so the app can jump back to it.
//! Nothing is stored for the Shelf and no model is involved.

use axum::{
    Json,
    extract::{Query, State},
    response::{IntoResponse, Response},
};
use hq_db::chat_shelf::{Row, Source};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use crate::WsState;
use crate::error::ApiError;

const DEFAULT_LIMIT: usize = 60;
const MAX_LIMIT: usize = 200;
/// Messages read per item asked for; see `shelf_handler`.
const ROWS_PER_ITEM: i64 = 3;
/// Longest address kept; a longer one is more likely a data blob than a link.
const MAX_URL_CHARS: usize = 500;

#[derive(Deserialize)]
pub(crate) struct ShelfQuery {
    /// `files`, `links` or `saved`.
    kind: Option<String>,
    /// For files: `you` (shared by the owner) or `hq` (made by HQ).
    by: Option<String>,
    limit: Option<usize>,
}

#[derive(Debug, Serialize, PartialEq)]
struct ShelfItem {
    /// `file`, `link` or `message` (a starred message).
    kind: &'static str,
    /// `you` or `hq`.
    by: &'static str,
    /// The file name, the address for a link, or the start of a starred message.
    name: String,
    /// A vault path for a file; a link has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mime: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<u64>,
    thread_id: String,
    thread_title: String,
    message_id: String,
    created_at: String,
}

/// A vault path that stays inside the vault: relative, with no `..` and no drive or root.
fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.starts_with('\\')
        && !path.contains(':')
        && path.split(['/', '\\']).all(|part| part != "..")
}

/// Web addresses in `text`, in order, without the punctuation a sentence puts after one.
pub(crate) fn links_in(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = ["https://", "http://"]
        .iter()
        .filter_map(|p| rest.find(p))
        .min()
    {
        let tail = &rest[at..];
        let end = tail
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | ')' | ']' | '`')
            })
            .unwrap_or(tail.len());
        let url = tail[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
        let scheme_only = url == "https://" || url == "http://";
        if !scheme_only && url.chars().count() <= MAX_URL_CHARS {
            found.push(url.to_string());
        }
        rest = &tail[end.max(1)..];
    }
    found
}

fn file_items(row: &Row, by: &'static str, files: Vec<serde_json::Value>) -> Vec<ShelfItem> {
    files
        .into_iter()
        .filter_map(|f| {
            let path = f.get("path")?.as_str()?.to_string();
            if !safe_path(&path) {
                return None;
            }
            let name = f
                .get("name")
                .and_then(|n| n.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(&path).to_string());
            Some(ShelfItem {
                kind: "file",
                by,
                name,
                mime: f.get("mime").and_then(|m| m.as_str()).map(str::to_string),
                size: f.get("size").and_then(|s| s.as_u64()),
                path: Some(path),
                thread_id: row.stored.message.thread_id.clone(),
                thread_title: row.thread_title.clone(),
                message_id: row.stored.message.message_id.clone(),
                created_at: row.stored.message.created_at.clone(),
            })
        })
        .collect()
}

/// Most characters of a starred message the Shelf lists; the app opens the whole message.
const SAVED_PREVIEW_CHARS: usize = 200;

/// The start of a starred message on one line, without the attachment marker.
fn saved_preview(content: &str) -> String {
    let text = crate::chat_uploads::strip_marker(content);
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = flat.chars().take(SAVED_PREVIEW_CHARS).collect();
    if flat.chars().count() > SAVED_PREVIEW_CHARS {
        out.push_str("...");
    }
    out
}

fn items_from(source: Source, rows: Vec<Row>) -> Vec<ShelfItem> {
    let mut out = Vec::new();
    let mut seen_links = std::collections::HashSet::new();
    for row in rows {
        match source {
            Source::SharedFiles => {
                let files = crate::chat_uploads::attachments_in(&row.stored.message.content);
                let values = files
                    .into_iter()
                    .filter_map(|a| serde_json::to_value(a).ok())
                    .collect();
                out.extend(file_items(&row, "you", values));
            }
            Source::MadeFiles => {
                let files = row
                    .stored
                    .meta
                    .as_ref()
                    .and_then(|m| m.get("files"))
                    .and_then(|f| f.as_array())
                    .cloned()
                    .unwrap_or_default();
                out.extend(file_items(&row, "hq", files));
            }
            Source::Starred => {
                let by = if row.stored.message.role == "user" {
                    "you"
                } else {
                    "hq"
                };
                out.push(ShelfItem {
                    kind: "message",
                    by,
                    name: saved_preview(&row.stored.message.content),
                    path: None,
                    mime: None,
                    size: None,
                    thread_id: row.stored.message.thread_id.clone(),
                    thread_title: row.thread_title.clone(),
                    message_id: row.stored.message.message_id.clone(),
                    created_at: row.stored.message.created_at.clone(),
                });
            }
            Source::Links => {
                let by = if row.stored.message.role == "user" {
                    "you"
                } else {
                    "hq"
                };
                // A link said twice shows once, at its newest message.
                for url in links_in(&row.stored.message.content) {
                    if !seen_links.insert(url.clone()) {
                        continue;
                    }
                    out.push(ShelfItem {
                        kind: "link",
                        by,
                        name: url,
                        path: None,
                        mime: None,
                        size: None,
                        thread_id: row.stored.message.thread_id.clone(),
                        thread_title: row.thread_title.clone(),
                        message_id: row.stored.message.message_id.clone(),
                        created_at: row.stored.message.created_at.clone(),
                    });
                }
            }
        }
    }
    out
}

pub(crate) async fn shelf_handler(
    State(state): State<Arc<WsState>>,
    headers: axum::http::HeaderMap,
    Query(q): Query<ShelfQuery>,
) -> Response {
    // Private chats join the Shelf only for an unlocked app, as in search.
    let include_private = crate::app_lock_api::unlocked(&state, &headers);
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let source = match (q.kind.as_deref().unwrap_or("files"), q.by.as_deref()) {
        ("links", _) => Source::Links,
        ("saved", _) => Source::Starred,
        ("files", Some("hq")) => Source::MadeFiles,
        ("files", None | Some("you") | Some("")) => Source::SharedFiles,
        ("files", Some(_)) => return ApiError::bad_request("by must be you or hq").into_response(),
        _ => return ApiError::bad_request("kind must be files, links or saved").into_response(),
    };
    // Read a few messages more than items wanted (one message can hold several files, and a link
    // said twice shows once), not the whole history: whole messages are loaded, and a phone on a
    // slow link is waiting on this.
    let rows_wanted = (limit as i64).saturating_mul(ROWS_PER_ITEM);
    match state
        .db
        .with_conn(|conn| hq_db::chat_shelf::rows(conn, source, rows_wanted, include_private))
    {
        Ok(rows) => {
            let mut items = items_from(source, rows);
            items.truncate(limit);
            Json(serde_json::json!({ "items": items })).into_response()
        }
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;

    async fn body(res: Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn state() -> Arc<WsState> {
        let dir = tempfile::tempdir().unwrap();
        Arc::new(WsState::new(dir.keep(), None))
    }

    fn query(kind: &str, by: Option<&str>) -> ShelfQuery {
        ShelfQuery {
            kind: Some(kind.into()),
            by: by.map(str::to_string),
            limit: None,
        }
    }

    #[test]
    fn links_are_pulled_out_clean() {
        let got = links_in("See https://example.com/a, and (http://example.org/b). Also https://");
        assert_eq!(got, ["https://example.com/a", "http://example.org/b"]);
        assert!(links_in("no links here").is_empty());
        let long = format!("https://example.com/{}", "x".repeat(600));
        assert!(links_in(&long).is_empty());
    }

    #[test]
    fn only_paths_inside_the_vault_are_shelved() {
        assert!(safe_path("_media/web/a.pdf"));
        assert!(safe_path("Exports/2026-11/Sheet.xlsx"));
        for bad in ["", "/etc/passwd", "../x", "a/../../x", "C:\\x", "a\\..\\b"] {
            assert!(!safe_path(bad), "{bad}");
        }
    }

    #[tokio::test]
    async fn the_shelf_splits_files_by_who_made_them_and_dedupes_links() {
        let state = state();
        state
            .db
            .with_conn(|c| {
                let t = hq_db::chat::create_thread(c, "School", "user", "web")?.thread_id;
                hq_db::chat::add_message(
                    c,
                    &t,
                    "user",
                    "receipt <hq-attachments>[{\"name\":\"r.pdf\",\"path\":\"_media/web/r.pdf\",\"mime\":\"application/pdf\",\"size\":10},{\"name\":\"bad\",\"path\":\"../secret\",\"mime\":\"x\",\"size\":1}]</hq-attachments>",
                )?;
                hq_db::chat::add_message_with_meta(
                    c,
                    &t,
                    "assistant",
                    "made it",
                    Some(&serde_json::json!({"files": [{"path": "Exports/s.xlsx", "name": "s.xlsx", "size": 5}]})),
                )?;
                hq_db::chat::add_message(c, &t, "assistant", "times: https://example.com/b")?;
                hq_db::chat::add_message(c, &t, "user", "again https://example.com/b")?;
                Ok(())
            })
            .unwrap();

        let mine = body(
            shelf_handler(
                State(state.clone()),
                Default::default(),
                Query(query("files", Some("you"))),
            )
            .await,
        )
        .await;
        let items = mine["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "the path outside the vault is dropped");
        assert_eq!(items[0]["name"], "r.pdf");
        assert_eq!(items[0]["by"], "you");
        assert_eq!(items[0]["thread_title"], "School");

        let made = body(
            shelf_handler(
                State(state.clone()),
                Default::default(),
                Query(query("files", Some("hq"))),
            )
            .await,
        )
        .await;
        assert_eq!(made["items"][0]["path"], "Exports/s.xlsx");
        assert_eq!(made["items"][0]["by"], "hq");

        let links = body(
            shelf_handler(
                State(state.clone()),
                Default::default(),
                Query(query("links", None)),
            )
            .await,
        )
        .await;
        let items = links["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "one link, said twice");
        assert_eq!(items[0]["by"], "you", "shown at its newest message");

        let bad = shelf_handler(
            State(state),
            Default::default(),
            Query(query("photos", None)),
        )
        .await;
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    }
}
