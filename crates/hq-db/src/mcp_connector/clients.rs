//! The owner-approved client registry: fixed OAuth clients the owner adds by hand, beside the
//! metadata-document clients (Claude). No open registration. A secret is generated here, shown
//! once and kept only as a SHA-256; redirect URIs are matched exactly.

use super::{hash, immediate, random_secret, revoke_grant};
use anyhow::{Result, bail};
use rusqlite::{Connection, OptionalExtension, params};

/// Prefix of a generated client id, which is never a URL, so it cannot be mistaken for a
/// metadata-document client.
pub const CLIENT_ID_PREFIX: &str = "hqclient_";
/// Prefix of a generated client secret.
pub const CLIENT_SECRET_PREFIX: &str = "hqs_";
pub const MAX_CLIENTS: i64 = 20;
pub const MAX_REDIRECT_URIS: usize = 5;
const MAX_NAME_CHARS: usize = 60;
const MAX_URI_LEN: usize = 512;

/// A registered client as the owner sees it. The secret is never part of it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Client {
    pub client_id: String,
    pub name: String,
    pub has_secret: bool,
    pub redirect_uris: Vec<String>,
    pub created_at: i64,
}

/// What `add_client` returns: the one time the secret is visible.
#[derive(Debug, Clone, serde::Serialize)]
pub struct NewClient {
    pub client_id: String,
    pub name: String,
    pub client_secret: Option<String>,
    pub redirect_uris: Vec<String>,
}

/// How a presented secret compares with the client's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretCheck {
    /// The client has no secret (a public client, bound by PKCE alone).
    NotRequired,
    Accepted,
    Refused,
}

/// A redirect URI HQ will store: https, or http on a loopback host; no fragment, no
/// credentials, no wildcard. Matching later is an exact string comparison.
pub fn valid_redirect_uri(uri: &str) -> bool {
    if uri.len() > MAX_URI_LEN || uri.contains('*') {
        return false;
    }
    let Ok(url) = url::Url::parse(uri) else {
        return false;
    };
    let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1"));
    let scheme_ok = url.scheme() == "https" || (url.scheme() == "http" && loopback);
    scheme_ok
        && url.host_str().is_some()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.as_str() == uri
}

fn clean_name(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    name.trim().to_string()
}

/// Adds a client. HQ makes the id, and the secret when `with_secret` is set.
pub fn add_client(
    conn: &Connection,
    name: &str,
    redirect_uris: &[String],
    with_secret: bool,
    now: i64,
) -> Result<NewClient> {
    let name = clean_name(name);
    if name.is_empty() {
        bail!("a client needs a name");
    }
    if redirect_uris.is_empty() || redirect_uris.len() > MAX_REDIRECT_URIS {
        bail!("a client needs between 1 and {MAX_REDIRECT_URIS} redirect URIs");
    }
    if let Some(bad) = redirect_uris.iter().find(|u| !valid_redirect_uri(u)) {
        bail!("redirect URI {bad:?} must be https (or http on localhost), exact, with no fragment");
    }
    let tx = immediate(conn)?;
    let count: i64 = tx.query_row("SELECT COUNT(*) FROM mcp_oauth_clients", [], |r| r.get(0))?;
    if count >= MAX_CLIENTS {
        bail!("too many clients; remove one first");
    }
    let client_id = format!(
        "{CLIENT_ID_PREFIX}{}",
        &uuid::Uuid::new_v4().simple().to_string()[..16]
    );
    let secret = with_secret.then(|| random_secret(CLIENT_SECRET_PREFIX));
    tx.execute(
        "INSERT INTO mcp_oauth_clients (client_id, name, secret_hash, redirect_uris, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            client_id,
            name,
            secret.as_deref().map(hash),
            serde_json::to_string(redirect_uris)?,
            now
        ],
    )?;
    tx.commit()?;
    Ok(NewClient {
        client_id,
        name,
        client_secret: secret,
        redirect_uris: redirect_uris.to_vec(),
    })
}

fn row_client(r: &rusqlite::Row) -> rusqlite::Result<Client> {
    let uris: String = r.get(3)?;
    Ok(Client {
        client_id: r.get(0)?,
        name: r.get(1)?,
        has_secret: r.get::<_, Option<String>>(2)?.is_some(),
        redirect_uris: serde_json::from_str(&uris).unwrap_or_default(),
        created_at: r.get(4)?,
    })
}

const COLS: &str = "client_id, name, secret_hash, redirect_uris, created_at";

pub fn get_client(conn: &Connection, client_id: &str) -> Result<Option<Client>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLS} FROM mcp_oauth_clients WHERE client_id = ?1"),
            params![client_id],
            row_client,
        )
        .optional()?)
}

pub fn list_clients(conn: &Connection) -> Result<Vec<Client>> {
    Ok(conn
        .prepare(&format!(
            "SELECT {COLS} FROM mcp_oauth_clients ORDER BY created_at, rowid"
        ))?
        .query_map([], row_client)?
        .collect::<rusqlite::Result<_>>()?)
}

/// Compares a presented secret with the client's, in constant time over the hashes.
pub fn check_secret(
    conn: &Connection,
    client_id: &str,
    presented: Option<&str>,
) -> Result<Option<SecretCheck>> {
    let stored: Option<Option<String>> = conn
        .query_row(
            "SELECT secret_hash FROM mcp_oauth_clients WHERE client_id = ?1",
            params![client_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(stored.map(|stored| match (stored, presented) {
        (None, _) => SecretCheck::NotRequired,
        (Some(want), Some(got)) if constant_eq(want.as_bytes(), hash(got).as_bytes()) => {
            SecretCheck::Accepted
        }
        _ => SecretCheck::Refused,
    }))
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Removes a client and, in the same transaction, revokes every grant it holds and drops its
/// waiting requests and unexchanged codes. False when there was no such client.
pub fn remove_client(conn: &Connection, client_id: &str, now: i64) -> Result<bool> {
    let tx = immediate(conn)?;
    let removed = tx.execute(
        "DELETE FROM mcp_oauth_clients WHERE client_id = ?1",
        params![client_id],
    )?;
    if removed == 0 {
        return Ok(false);
    }
    let ids: Vec<String> = tx
        .prepare("SELECT id FROM mcp_oauth_grants WHERE client_id = ?1 AND revoked_at IS NULL")?
        .query_map(params![client_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in &ids {
        revoke_grant(&tx, id, "the owner removed the client", now)?;
    }
    tx.execute(
        "DELETE FROM mcp_oauth_requests WHERE client_id = ?1",
        params![client_id],
    )?;
    tx.execute(
        "DELETE FROM mcp_oauth_codes WHERE client_id = ?1 AND used = 0",
        params![client_id],
    )?;
    tx.commit()?;
    Ok(true)
}
