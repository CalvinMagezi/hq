//! Apps that read notes (`docs/APP_NOTES.md`): an app holding a notes key lists and reads the
//! notes in the folders the owner picked, and writes only into one inbox folder. The key is its own
//! credential, not a web sign-in, so the web auth middleware leaves `/api/app-notes` to this module
//! and every other route refuses the key.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{DefaultBodyLimit, Path as UrlPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hq_core::config::{Audience, EgressConfig, Recipient};
use hq_db::app_notes::{self, AppKey, Item};
use hq_db::provenance::SourceKind;
use hq_tools::egress_gate::{self, Screened, Who};
use hq_tools::provenance::{Recorder, Writer};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::WsState;
use crate::error::ApiError;

/// Everything under here checks a notes key of its own.
pub(crate) const BASE: &str = "/api/app-notes";
const NOTES_ROOT: &str = "Notebooks";
const MAX_NOTES: usize = 5_000;
const MAX_NOTE_BYTES: u64 = 1024 * 1024;
const MAX_MARKDOWN_BYTES: usize = 512 * 1024;
const MAX_PICTURE_BYTES: usize = 4 * 1024 * 1024;
const MAX_BODY_BYTES: usize = 7 * 1024 * 1024;
const MAX_TITLE_BYTES: usize = 100;
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
/// Where an app asks for its picture to go.
const PICTURE_MARK: &str = "![[picture]]";
/// The frontmatter an app may set. Anything else (a pin, a review state) would let it steer HQ.
const KEPT_FIELDS: [&str; 3] = ["tags", "type", "audience"];
const ID_FIELD: &str = "app_note_id";
const TOOL: &str = "app_notes";

/// One write at a time, so two copies of the same send cannot both make a note.
static WRITE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(crate) fn is_app_notes_path(path: &str) -> bool {
    path.strip_prefix(BASE)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub(crate) fn routes() -> Router<Arc<WsState>> {
    Router::new()
        .route(BASE, get(list_handler))
        .route("/api/app-notes/hello", get(hello_handler))
        .route("/api/app-notes/note", get(note_handler))
        .route(
            "/api/app-notes/inbox/{client_id}",
            put(inbox_handler).layer(DefaultBodyLimit::max(MAX_BODY_BYTES)),
        )
}

/// The name folder rules (`egress.rules`) know an app by: its key's name as a slug.
pub(crate) fn slug(name: &str) -> String {
    let dashed: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    dashed
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// `raw` as a folder a key may name: inside `Notebooks`, nothing hidden, no `..`.
pub(crate) fn clean_folder(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.contains('\\') {
        return None;
    }
    let mut parts = Vec::new();
    for part in Path::new(trimmed).components() {
        match part {
            Component::Normal(p) => {
                let p = p.to_str()?;
                if p.starts_with('.') {
                    return None;
                }
                parts.push(p.to_string());
            }
            _ => return None,
        }
    }
    (parts.len() >= 2 && parts[0] == NOTES_ROOT).then(|| parts.join("/"))
}

/// The real path of `rel`, only when no part of it is a symlink that leads somewhere else.
fn unlinked(vault: &Path, rel: &str) -> Option<PathBuf> {
    let real = std::fs::canonicalize(vault.join(rel)).ok()?;
    let expected = std::fs::canonicalize(vault).ok()?.join(rel);
    (real == expected).then_some(real)
}

fn within(rel: &str, folder: &str) -> bool {
    rel.strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn readable_folders(key: &AppKey) -> impl Iterator<Item = &String> {
    key.folders.iter().chain(std::iter::once(&key.inbox))
}

fn in_scope(key: &AppKey, rel: &str) -> bool {
    rel.ends_with(".md")
        && !rel.split('/').any(|p| p.starts_with('.') || p == "..")
        && readable_folders(key).any(|f| within(rel, f))
}

/// Whether the note marks itself private, either way HQ reads that mark.
fn marked_private(raw: &str) -> bool {
    let front = hq_core::frontmatter_utils::split_frontmatter(raw.trim_start()).0;
    let fields = hq_db::note_index::meta::parse_front_matter(front);
    hq_db::note_changes::is_private(raw)
        || hq_db::note_index::meta::yaml_str(&fields, "visibility")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("private"))
}

/// What keeps a note from an app: its own private mark, or the owner's folder rule.
fn held(key: &AppKey, rules: &EgressConfig, rel: &str, raw: &str) -> bool {
    (!key.include_private && marked_private(raw)) || rules.refusal(rel, &audience(key)).is_some()
}

fn audience(key: &AppKey) -> Audience {
    Audience::one(Recipient::new(slug(&key.name)))
}

fn sha_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "that key is not valid" })),
    )
        .into_response()
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The key a request presents, or the answer refusing it.
fn key_of(state: &WsState, headers: &HeaderMap) -> Result<AppKey, Box<Response>> {
    let presented = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or_else(|| Box::new(unauthorized()))?;
    match state
        .db
        .with_conn(|c| app_notes::verify(c, presented, now()))
    {
        Ok(Some(key)) => Ok(key),
        Ok(None) => Err(Box::new(unauthorized())),
        Err(e) => Err(Box::new(ApiError::internal(e).into_response())),
    }
}

/// Writes the ledger rows for what an app was given or refused. A failure is logged, not served:
/// the ledger records, it does not decide.
fn record(state: &WsState, key: &AppKey, screened: &Screened) {
    if screened.sent.is_empty() && screened.withheld.is_empty() {
        return;
    }
    let actor = format!("app:{}", slug(&key.name));
    let trace = hq_db::ledger::new_trace_id();
    let since = egress_gate::recent();
    let who = Who {
        actor: &actor,
        trace_id: &trace,
        tool: TOOL,
    };
    if let Err(e) = state
        .db
        .with_conn(|c| egress_gate::record(c, &who, &audience(key), screened, true, Some(&since)))
    {
        tracing::warn!("app notes: could not record what was sent: {e:#}");
    }
}

#[derive(Deserialize)]
struct HelloQuery {
    #[serde(default)]
    key: String,
    #[serde(default)]
    nonce: String,
}

/// `GET /api/app-notes/hello?key=<id>&nonce=<n>`: proof that this is the HQ that made the key,
/// so an app never sends its key to another program holding a loopback port.
async fn hello_handler(State(state): State<Arc<WsState>>, Query(q): Query<HelloQuery>) -> Response {
    let Ok(nonce) = hq_core::server_proof::decode_nonce(&q.nonce) else {
        return ApiError::bad_request("nonce must be 16 to 64 bytes, base64url without padding")
            .into_response();
    };
    if !app_notes::is_id(&q.key) {
        return ApiError::not_found().into_response();
    }
    match state.db.with_conn(|c| app_notes::key_hash(c, &q.key)) {
        Ok(Some(hash)) => Json(json!({
            "v": 1,
            "proof": hq_core::server_proof::answer_app_key(&hash, &nonce),
        }))
        .into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

struct Listing {
    notes: Vec<Value>,
    held: Screened,
    truncated: bool,
}

/// Every note file in the folders, by vault path. Symlinks and hidden names are not followed.
fn note_files(vault: &Path, key: &AppKey) -> (BTreeMap<String, PathBuf>, bool) {
    let mut found = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut queue: Vec<String> = readable_folders(key).cloned().collect();
    while let Some(folder) = queue.pop() {
        if !seen.insert(folder.clone()) {
            continue;
        }
        let Some(dir) = unlinked(vault, &folder) else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let rel = format!("{folder}/{name}");
            if kind.is_dir() {
                queue.push(rel);
            } else if kind.is_file() && name.ends_with(".md") {
                found.insert(rel, entry.path());
            }
        }
    }
    let truncated = found.len() > MAX_NOTES;
    while found.len() > MAX_NOTES {
        found.pop_last();
    }
    (found, truncated)
}

fn listing(vault: &Path, key: &AppKey, rules: &EgressConfig) -> Listing {
    let (files, truncated) = note_files(vault, key);
    let mut notes = Vec::with_capacity(files.len());
    let mut kept_back = Screened::default();
    for (rel, path) in files {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        // Too large to hand over, or not text: left out rather than failing the whole list.
        let Some(raw) = (meta.len() <= MAX_NOTE_BYTES)
            .then(|| std::fs::read_to_string(&path).ok())
            .flatten()
        else {
            continue;
        };
        if held(key, rules, &rel, &raw) {
            kept_back.withheld.insert(rel);
            continue;
        }
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        notes.push(json!({
            "path": rel,
            "hash": sha_hex(raw.as_bytes()),
            "modified": modified,
            "size": meta.len(),
        }));
    }
    Listing {
        notes,
        held: kept_back,
        truncated,
    }
}

/// `GET /api/app-notes`: the folders, the inbox and every note in them, with an `ETag` so an
/// unchanged answer costs almost nothing.
async fn list_handler(State(state): State<Arc<WsState>>, headers: HeaderMap) -> Response {
    let key = match key_of(&state, &headers) {
        Ok(key) => key,
        Err(refused) => return *refused,
    };
    let vault = state.vault_path.clone();
    let scoped = key.clone();
    let found = tokio::task::spawn_blocking(move || {
        listing(&vault, &scoped, &egress_gate::current_rules())
    })
    .await;
    let found = match found {
        Ok(found) => found,
        Err(e) => return ApiError::internal(e).into_response(),
    };
    record(&state, &key, &found.held);
    let body = json!({
        "v": 1,
        "folders": key.folders,
        "inbox": key.inbox,
        "notes": found.notes,
        "held_back": found.held.withheld.len(),
        "truncated": found.truncated,
    })
    .to_string();
    let etag = format!("\"{}\"", sha_hex(body.as_bytes()));
    let unchanged = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        // A proxy that compresses the answer marks the tag weak.
        .is_some_and(|v| v.trim().trim_start_matches("W/") == etag);
    let mut response = if unchanged {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        ([(header::CONTENT_TYPE, "application/json")], body).into_response()
    };
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(&etag) {
        headers.insert(header::ETAG, value);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[derive(Deserialize)]
struct NoteQuery {
    #[serde(default)]
    path: String,
}

/// `GET /api/app-notes/note?path=`: one note, only from the folders the key names.
async fn note_handler(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    Query(q): Query<NoteQuery>,
) -> Response {
    let key = match key_of(&state, &headers) {
        Ok(key) => key,
        Err(refused) => return *refused,
    };
    let raw = in_scope(&key, &q.path)
        .then(|| unlinked(&state.vault_path, &q.path))
        .flatten()
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= MAX_NOTE_BYTES))
        .and_then(|p| std::fs::read_to_string(p).ok());
    let Some(raw) = raw else {
        return ApiError::not_found().into_response();
    };
    let mut screened = Screened::default();
    if held(&key, &egress_gate::current_rules(), &q.path, &raw) {
        screened.withheld.insert(q.path.clone());
        record(&state, &key, &screened);
        return ApiError::not_found().into_response();
    }
    screened.sent.insert(q.path.clone());
    record(&state, &key, &screened);
    Json(json!({ "path": q.path, "hash": sha_hex(raw.as_bytes()), "markdown": raw }))
        .into_response()
}

#[derive(Deserialize)]
struct Sent {
    #[serde(default)]
    title: String,
    #[serde(default)]
    markdown: String,
    picture_png_base64: Option<String>,
}

/// What an app sent, checked.
struct Incoming {
    title: String,
    markdown: String,
    picture: Option<Vec<u8>>,
    hash: String,
}

fn check(sent: Sent) -> Result<Incoming, Box<Response>> {
    let refused = |why: &str| Box::new(ApiError::bad_request(why).into_response());
    let too_large = |what: &str| {
        Box::new(
            (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(json!({ "error": format!("the {what} is too large") })),
            )
                .into_response(),
        )
    };
    if sent.markdown.len() > MAX_MARKDOWN_BYTES {
        return Err(too_large("note"));
    }
    let picture = match sent.picture_png_base64.filter(|p| !p.is_empty()) {
        Some(text) => {
            let bytes = BASE64
                .decode(text.as_bytes())
                .map_err(|_| ApiError::bad_request("the picture is not base64").into_response())?;
            if bytes.len() > MAX_PICTURE_BYTES {
                return Err(too_large("picture"));
            }
            if !bytes.starts_with(PNG_MAGIC) {
                return Err(refused("the picture is not a PNG"));
            }
            Some(bytes)
        }
        None => None,
    };
    let mut hasher = Sha256::new();
    for part in [
        sent.title.as_bytes(),
        sent.markdown.as_bytes(),
        picture.as_deref().unwrap_or_default(),
    ] {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    Ok(Incoming {
        title: sent.title,
        markdown: sent.markdown,
        picture,
        hash: format!("{:x}", hasher.finalize()),
    })
}

/// A file name from a title: letters (of any language), digits, spaces, `-` and `_`.
fn safe_stem(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                ' '
            }
        })
        .collect();
    let mut stem = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    while stem.len() > MAX_TITLE_BYTES {
        stem.pop();
    }
    // Names that open with `_` are HQ's own, so a title cannot start one.
    let stem = stem
        .trim_matches(|c: char| c == ' ' || c == '_')
        .to_string();
    if stem.is_empty() {
        "Untitled".to_string()
    } else {
        stem
    }
}

/// The note as HQ saves it. The same send always renders the same bytes.
fn render(key: &AppKey, client_id: &str, markdown: &str, picture_rel: Option<&str>) -> String {
    let (front, body) = hq_core::frontmatter_utils::split_frontmatter(markdown);
    let given = hq_db::note_index::meta::parse_front_matter(front);
    let mut fields = serde_yaml::Mapping::new();
    for name in KEPT_FIELDS {
        if let Some(value) = given.get(name) {
            fields.insert(name.into(), value.clone());
        }
    }
    fields.insert("source".into(), slug(&key.name).into());
    fields.insert(ID_FIELD.into(), client_id.into());
    let front = serde_yaml::to_string(&fields).unwrap_or_default();

    let link = picture_rel.map(|rel| format!("[Drawing](vault:{})", rel.replace(' ', "%20")));
    let mut body = body.trim_start_matches(['\r', '\n']).to_string();
    match (&link, body.contains(PICTURE_MARK)) {
        (Some(link), true) => body = body.replace(PICTURE_MARK, link),
        (Some(link), false) => body = format!("{}\n\n{link}\n", body.trim_end()),
        (None, _) => body = body.replace(PICTURE_MARK, ""),
    }
    format!("---\n{front}---\n{body}")
}

fn picture_rel(note_rel: &str) -> String {
    format!("{}.png", note_rel.strip_suffix(".md").unwrap_or(note_rel))
}

/// Writes the picture (when there is one) and the note, and notes both.
fn save(
    state: &WsState,
    key: &AppKey,
    rel: &str,
    note: &str,
    picture: Option<&[u8]>,
) -> std::io::Result<()> {
    let write = |rel: &str, bytes: &[u8]| {
        hq_vault::notes::write_atomic(&state.vault_path.join(rel), bytes)
            .map_err(std::io::Error::other)
    };
    if let Some(bytes) = picture {
        write(&picture_rel(rel), bytes)?;
    }
    write(rel, note.as_bytes())?;
    crate::vault_api::index_web_note(state, &state.vault_path.join(rel), note);
    // The words come through another program, so they never count as typed into HQ by the owner.
    let writer = Writer {
        actor_id: Some(format!("app:{}", slug(&key.name))),
        source_kind: SourceKind::Imported,
        session_id: None,
        task_id: None,
    };
    Recorder::new(Arc::new(state.db.clone()), state.vault_path.clone()).record(rel, &writer);
    Ok(())
}

/// A free note name in the inbox for `title`: neither the note nor its picture exists.
fn free_rel(vault: &Path, inbox: &str, title: &str) -> String {
    let stem = safe_stem(title);
    let mut n = 1u32;
    loop {
        let rel = match n {
            1 => format!("{inbox}/{stem}.md"),
            n => format!("{inbox}/{stem} {n}.md"),
        };
        let taken = |rel: &str| vault.join(rel).symlink_metadata().is_ok();
        if !taken(&rel) && !taken(&picture_rel(&rel)) {
            return rel;
        }
        n += 1;
    }
}

/// A note in the inbox that already carries this id with exactly these words: a send that was
/// saved but never recorded (HQ stopped between the two).
fn unrecorded(
    vault: &Path,
    key: &AppKey,
    client_id: &str,
    incoming: &Incoming,
) -> Option<(String, String)> {
    let dir = unlinked(vault, &key.inbox)?;
    std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let name = entry.file_name().into_string().ok()?;
        if !name.ends_with(".md") || !entry.file_type().ok()?.is_file() {
            return None;
        }
        let rel = format!("{}/{name}", key.inbox);
        let raw = std::fs::read_to_string(entry.path()).ok()?;
        let picture = incoming.picture.as_ref().map(|_| picture_rel(&rel));
        let expected = render(key, client_id, &incoming.markdown, picture.as_deref());
        (raw == expected).then_some((rel, raw))
    })
}

/// Whether the note, and the picture beside it, are still as HQ wrote them.
fn untouched(vault: &Path, item: &Item, new_picture: bool) -> bool {
    let same = |rel: &str, hash: &str| {
        unlinked(vault, rel)
            .and_then(|p| std::fs::read(p).ok())
            .is_some_and(|b| sha_hex(&b) == hash)
    };
    let picture = picture_rel(&item.path);
    same(&item.path, &item.file_hash)
        && match &item.picture_hash {
            Some(hash) => same(&picture, hash),
            // No picture of ours there: one that appeared since is not ours to replace.
            None => !new_picture || vault.join(&picture).symlink_metadata().is_err(),
        }
}

fn answer(path: &str, hash: &str, outcome: &str) -> Response {
    Json(json!({ "path": path, "hash": hash, "outcome": outcome })).into_response()
}

fn put_note(state: &WsState, key: &AppKey, client_id: &str, incoming: Incoming) -> Response {
    let vault = state.vault_path.as_path();
    let item = match state
        .db
        .with_conn(|c| app_notes::item(c, &key.inbox, client_id))
    {
        Ok(item) => item,
        Err(e) => return ApiError::internal(e).into_response(),
    };
    if let Some(item) = &item
        && item.request_hash == incoming.hash
    {
        return answer(&item.path, &item.file_hash, "unchanged");
    }
    // The inbox must be a real folder inside the notes before anything is written to it.
    if std::fs::create_dir_all(vault.join(&key.inbox)).is_err()
        || unlinked(vault, &key.inbox).is_none()
    {
        return ApiError::Conflict("the inbox folder cannot be written".into()).into_response();
    }
    let picture_hash = incoming.picture.as_deref().map(sha_hex);
    let in_place = item
        .as_ref()
        .filter(|i| within(&i.path, &key.inbox) && untouched(vault, i, incoming.picture.is_some()));
    let (rel, note, outcome, write) = if let Some(old) = in_place {
        // A picture sent before stays linked when this send has none.
        let keeps = incoming.picture.is_some() || old.picture_hash.is_some();
        let picture = keeps.then(|| picture_rel(&old.path));
        let note = render(key, client_id, &incoming.markdown, picture.as_deref());
        (old.path.clone(), note, "updated", true)
    } else if item.is_none()
        && let Some((rel, raw)) = unrecorded(vault, key, client_id, &incoming)
    {
        (rel, raw, "unchanged", false)
    } else {
        let rel = free_rel(vault, &key.inbox, &incoming.title);
        let picture = incoming.picture.as_ref().map(|_| picture_rel(&rel));
        let note = render(key, client_id, &incoming.markdown, picture.as_deref());
        let outcome = if item.is_some() {
            "written_beside"
        } else {
            "created"
        };
        (rel, note, outcome, true)
    };
    // The same lock HQ's own note edits take, so neither overwrites the other mid-way. Under it,
    // look once more: the note to update is still ours, or the new name is still free.
    let _held = hq_vault::note_lock::lock_note(&rel);
    let still = match outcome {
        "updated" => in_place.is_some_and(|i| untouched(vault, i, false)),
        "unchanged" => true,
        _ => vault.join(&rel).symlink_metadata().is_err(),
    };
    if !still {
        return ApiError::Conflict("the note changed while being saved, send it again".into())
            .into_response();
    }
    if write && let Err(e) = save(state, key, &rel, &note, incoming.picture.as_deref()) {
        return ApiError::internal(e).into_response();
    }
    let file_hash = sha_hex(note.as_bytes());
    let saved = Item {
        client_id: client_id.to_string(),
        picture_hash: picture_hash.or_else(|| in_place.and_then(|i| i.picture_hash.clone())),
        path: rel,
        file_hash,
        request_hash: incoming.hash,
    };
    if let Err(e) = state
        .db
        .with_conn(|c| app_notes::save_item(c, &key.inbox, &saved, now()))
    {
        return ApiError::internal(e).into_response();
    }
    answer(&saved.path, &saved.file_hash, outcome)
}

fn is_client_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// `PUT /api/app-notes/inbox/{client_id}`: a note and one picture into the inbox. Safe to send
/// again; a note the owner changed in HQ is never overwritten.
async fn inbox_handler(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    UrlPath(client_id): UrlPath<String>,
    body: Result<Json<Sent>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let key = match key_of(&state, &headers) {
        Ok(key) => key,
        Err(refused) => return *refused,
    };
    if !is_client_id(&client_id) {
        return ApiError::bad_request("the id must be 8 to 64 letters, digits or dashes")
            .into_response();
    }
    let sent = match body {
        Ok(Json(sent)) => sent,
        Err(e) => {
            return (e.status(), Json(json!({ "error": e.body_text() }))).into_response();
        }
    };
    let incoming = match check(sent) {
        Ok(incoming) => incoming,
        Err(refused) => return *refused,
    };
    let _one_at_a_time = WRITE_LOCK.lock().await;
    tokio::task::spawn_blocking(move || put_note(&state, &key, &client_id, incoming))
        .await
        .unwrap_or_else(|e| ApiError::internal(e).into_response())
}
