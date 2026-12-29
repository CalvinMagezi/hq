//! The owner's screen of the Lockbox (`docs/security/LOCKBOX.md`): what is in it, what used it,
//! putting an item in, taking one out, switching one off, how far each caller goes with each item, and
//! opening it again after Stop everything.
//!
//! Owner-only, like `secrets_api`: every route refuses an API key and an instance with no web
//! sign-in. No answer carries a value. Nothing in the tools, the agent or the MCP gateway names
//! these routes or what they call to open, allow or switch on
//! (`tests/lockbox_stays_with_the_owner.rs`).

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use hq_lockbox::{Access, Grant, Kind, Lockbox, LockboxError, Who};
use hq_tools::lockbox::door::levels;
use hq_tools::secret_intake::LockboxTarget;
use serde::Deserialize;
use serde_json::{Value, json};
use zeroize::{Zeroize, Zeroizing};

use crate::WsState;
use crate::auth::WebCredential;
use crate::error::ApiError;
use crate::secrets_api::require_owner;

const USES_SHOWN: usize = 100;
/// Lines read to make that many, since repeats become one line.
const USES_READ: usize = 1_000;

pub(crate) fn routes(router: Router<Arc<WsState>>) -> Router<Arc<WsState>> {
    router
        .route("/api/lockbox", get(show))
        .route("/api/lockbox/items", post(put))
        .route("/api/lockbox/logins/import", post(import))
        .route("/api/lockbox/items/{name}", delete(remove))
        .route("/api/lockbox/items/{name}/on", post(set_on))
        .route("/api/lockbox/shut", post(set_shut))
        .route("/api/lockbox/permissions", post(set_level))
        .route("/api/lockbox/permissions/remove", post(disallow))
}

pub(crate) fn api_error(e: LockboxError) -> ApiError {
    let text = e.to_string();
    match e {
        LockboxError::NotFound(_) => ApiError::NotFound(text),
        LockboxError::Exists(_) | LockboxError::Frozen => ApiError::Conflict(text),
        LockboxError::Invalid(_) => ApiError::Unprocessable(text),
        LockboxError::NotHere | LockboxError::NoKey(_) => ApiError::Unavailable(text),
        _ => ApiError::Internal(text),
    }
}

pub(crate) type Owner = Option<axum::Extension<WebCredential>>;

/// Runs `f` on the Lockbox for the owner, off the async runtime: it reads files, and on a Mac the
/// first use reads the Keychain.
async fn owner(
    state: &Arc<WsState>,
    headers: &HeaderMap,
    credential: Owner,
    f: impl FnOnce(&Lockbox) -> hq_lockbox::Result<Value> + Send + 'static,
) -> Response {
    let db = state.db.clone();
    if let Some(refused) = require_owner(state, headers, credential.as_ref().map(|e| &e.0)).await {
        return refused;
    }
    let done = tokio::task::spawn_blocking(move || {
        let lockbox = hq_lockbox::installed()?;
        let mut out = f(&lockbox)?;
        add_callers(&db, &lockbox, &mut out);
        hq_lockbox::Result::Ok(out)
    })
    .await;
    match done {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => api_error(e).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

pub(crate) fn picture(b: &Lockbox) -> Value {
    json!({
        "items": b.list(),
        // Whose each website login is: two for one site look alike without it.
        "accounts": b.accounts_for_owner().unwrap_or_default(),
        "shut": b.is_frozen(),
        "trouble": b.trouble(),
        "permissions": in_force(b.grants().unwrap_or_default()),
        "uses": hq_lockbox::folded(b.uses(USES_READ)).into_iter().take(USES_SHOWN).collect::<Vec<_>>(),
        "known_tools": crate::tool_connect_api::known_tools(),
    })
}

/// One line for each caller and item: the permission that counts now, and, for one that ends, the
/// level that holds afterwards as `then`.
fn in_force(grants: Vec<Grant>) -> Vec<Value> {
    let mut lines: Vec<(Grant, Value)> = Vec::new();
    for g in grants {
        match lines
            .iter_mut()
            .find(|(first, _)| first.who == g.who && first.item == g.item)
        {
            Some((_, line)) => line["then"] = json!(g.access),
            None => {
                let line = json!(g);
                lines.push((g, line));
            }
        }
    }
    lines.into_iter().map(|(_, line)| line).collect()
}

/// Everybody the owner can set a level for, for the same answer.
pub(crate) fn add_callers(db: &hq_db::Database, lockbox: &Lockbox, picture: &mut Value) {
    match levels::callers(db) {
        Ok(mut callers) => {
            let grants = lockbox.grants().unwrap_or_default();
            let items = tools_and_keys(lockbox);
            for caller in &mut callers {
                caller.shut_out = caller.is_shut_out(&grants, &items, lockbox.now());
            }
            picture["callers"] = json!(callers);
        }
        Err(e) => tracing::warn!(error = %e, "lockbox: who is connected could not be read"),
    }
}

/// The name of everything a level can be set for.
fn tools_and_keys(b: &Lockbox) -> Vec<String> {
    b.list()
        .into_iter()
        .filter(|m| m.kind != Kind::WebsiteLogin)
        .map(|m| m.name)
        .collect()
}

/// How far one caller goes, as the owner picked it on a sheet.
#[derive(Clone, Deserialize)]
pub(crate) struct Chosen {
    who: Who,
    access: Access,
}

/// The picks, checked against who is connected now: a level for a name nobody has would wait for
/// whoever takes that name.
pub(crate) fn checked(db: &hq_db::Database, chosen: &[Chosen]) -> hq_lockbox::Result<()> {
    if chosen.is_empty() {
        return Ok(());
    }
    let callers = levels::callers(db).map_err(|e| LockboxError::Invalid(e.to_string()))?;
    for c in chosen {
        let Some(caller) = callers.iter().find(|k| k.who == c.who) else {
            return Err(LockboxError::Invalid(format!(
                "{} is not connected to HQ any more",
                c.who
            )));
        };
        if c.access > caller.max {
            return Err(LockboxError::Invalid(format!(
                "{} can go no further than \"{}\"",
                caller.name,
                levels::word(caller.max)
            )));
        }
    }
    Ok(())
}

/// Writes the picks for one item, to last until changed or until the time given.
pub(crate) fn give(
    b: &Lockbox,
    item: &str,
    chosen: &[Chosen],
    until: Option<i64>,
) -> hq_lockbox::Result<()> {
    if chosen.is_empty() {
        return Ok(());
    }
    if b.meta(item)?.kind == Kind::WebsiteLogin {
        return Err(LockboxError::Invalid(
            "a website login is never given to an agent: HQ signs in for it and asks you".into(),
        ));
    }
    for c in chosen {
        if c.who == Who::Helpers {
            // What a card once gave one kind of helper would go before what the owner says of all.
            // One with an end lies over it instead, and it holds again afterwards.
            let mut kinds: Vec<Who> = b
                .grants()?
                .into_iter()
                .filter(|g| g.item == item && levels::is_one_kind_of_helper(&g.who))
                .map(|g| g.who)
                .collect();
            kinds.dedup();
            for kind in kinds {
                match until {
                    Some(_) => b.allow(kind, item, c.access, until)?,
                    None => drop(b.disallow(&kind, item)?),
                }
            }
        }
        b.allow(c.who.clone(), item, c.access, until)?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct LevelBody {
    who: Who,
    access: Access,
    /// None for every tool and key there is.
    #[serde(default)]
    item: Option<String>,
    /// How long it lasts, in seconds. None: until the owner changes it.
    #[serde(default)]
    for_secs: Option<u32>,
}

/// The shortest and longest a level with an end can last.
const FOR_SECS: std::ops::RangeInclusive<u32> = 60..=31 * 86_400;

async fn set_level(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    Json(body): Json<LevelBody>,
) -> Response {
    let db = state.db.clone();
    owner(&state, &headers, who, move |b| {
        let chosen = [Chosen {
            who: body.who,
            access: body.access,
        }];
        checked(&db, &chosen)?;
        // Checked before anything is written, so "every item" cannot be left half done.
        if let Some(secs) = body.for_secs
            && (!FOR_SECS.contains(&secs) || body.access.is_off())
        {
            return Err(LockboxError::Invalid(
                "a level can end after a minute to 31 days, and Off has no end".into(),
            ));
        }
        let until = body.for_secs.map(|secs| b.now() + i64::from(secs));
        let every = body.item.is_none();
        let items = match body.item {
            Some(item) => vec![item],
            None => tools_and_keys(b),
        };
        for item in &items {
            give(b, item, &chosen, until)?;
            crate::lockbox_cards::settle(&db, &chosen[0].who, item, body.access, every);
        }
        Ok(picture(b))
    })
    .await
}

async fn show(State(state): State<Arc<WsState>>, headers: HeaderMap, who: Owner) -> Response {
    owner(&state, &headers, who, |b| Ok(picture(b))).await
}

#[derive(Deserialize)]
struct PutBody {
    name: String,
    #[serde(default)]
    label: String,
    sites: Vec<String>,
    #[serde(default)]
    send_as: String,
    values: Values,
    #[serde(default)]
    replace: bool,
    /// How far each caller may go with it.
    #[serde(default)]
    agents: Vec<Chosen>,
}

/// What the owner typed, wiped when the request is over.
#[derive(Deserialize)]
#[serde(transparent)]
struct Values(HashMap<String, String>);

impl Drop for Values {
    fn drop(&mut self) {
        self.0.values_mut().for_each(Zeroize::zeroize);
    }
}

async fn put(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    // Text and not `Json`, whose error could quote a piece of what was typed into a log.
    body: String,
) -> Response {
    let body = Zeroizing::new(body);
    let db = state.db.clone();
    owner(&state, &headers, who, move |b| {
        let bad = |m: &str| LockboxError::Invalid(m.into());
        let body: PutBody =
            serde_json::from_str(&body).map_err(|_| bad("this form was not understood"))?;
        checked(&db, &body.agents)?;
        let send_as = hq_lockbox::SendAs::parse(&body.send_as)?;
        let mut values = Vec::new();
        for (field, label) in send_as.fields() {
            match body.values.0.get(*field).map(|v| v.trim()) {
                Some(v) if !v.is_empty() => values.push((*field, v)),
                _ => return Err(bad(&format!("{label} is empty"))),
            }
        }
        LockboxTarget {
            name: body.name.trim().to_string(),
            label: body.label.clone(),
            sites: body.sites.clone(),
            send_as,
            replaces: body.replace,
            account: None,
            more: Vec::new(),
        }
        .store(b, &values)?;
        give(b, body.name.trim(), &body.agents, None)?;
        Ok(picture(b))
    })
    .await
}

/// The file a password manager exported, as it is. Answers with the Lockbox and what became of the file.
async fn import(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    body: String,
) -> Response {
    let body = Zeroizing::new(body);
    owner(&state, &headers, who, move |b| {
        let file = hq_lockbox::read_export(&body)?;
        let done = b.import(&file.logins)?;
        let mut out = picture(b);
        out["imported"] = json!(done);
        out["imported"]["left_out"] = json!(file.left_out.len());
        Ok(out)
    })
    .await
}

async fn remove(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    Path(name): Path<String>,
) -> Response {
    owner(&state, &headers, who, move |b| {
        let was = b.meta(&name).ok();
        b.remove(&name)?;
        if was
            .as_ref()
            .is_some_and(hq_tools::github_user::account::is_github)
        {
            // The record of its App goes with it.
            if let Err(e) = hq_tools::github::app::Store::standard().delete() {
                tracing::warn!(error = %e, "github: the App's files were not removed");
            }
        }
        if was.is_some_and(|m| m.kind == hq_lockbox::Kind::SignIn) {
            crate::tool_connect_api::forget(&name);
        }
        Ok(picture(b))
    })
    .await
}

#[derive(Deserialize)]
struct OnBody {
    on: bool,
}

async fn set_on(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    Path(name): Path<String>,
    Json(body): Json<OnBody>,
) -> Response {
    owner(&state, &headers, who, move |b| {
        b.set_on(&name, body.on)?;
        Ok(picture(b))
    })
    .await
}

#[derive(Deserialize)]
struct ShutBody {
    shut: bool,
}

async fn set_shut(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    Json(body): Json<ShutBody>,
) -> Response {
    owner(&state, &headers, who, move |b| {
        if body.shut {
            b.freeze()?;
        } else {
            b.unfreeze()?;
        }
        Ok(picture(b))
    })
    .await
}

#[derive(Deserialize)]
struct PermissionBody {
    who: Who,
    item: String,
}

async fn disallow(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    Json(body): Json<PermissionBody>,
) -> Response {
    owner(&state, &headers, who, move |b| {
        b.disallow(&body.who, &body.item)?;
        Ok(picture(b))
    })
    .await
}

#[cfg(all(test, unix))]
mod level_tests;
#[cfg(all(test, unix))]
mod request_tests;
#[cfg(all(test, unix))]
pub(crate) mod tests;
