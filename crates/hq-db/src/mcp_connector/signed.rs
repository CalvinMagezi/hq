//! Refresh tokens any hub can check without having stored them.
//!
//! A refresh token is `hqr_<grant id>.<counter>.<mac>`: the grant it belongs to, how many times
//! that grant has refreshed, and a BLAKE3 keyed hash of both under a key kept on the grant row.
//! The grant row travels in every backup, so a hub that took over from an older copy still holds
//! the key and accepts a token its predecessor issued after that copy was taken. Without this, a
//! connection that refreshed in the last quarter hour before a failover would be refused and ask
//! to connect again. A copy cannot know what was disconnected since, so a restored grant is held
//! until the owner turns it back on (`crate::copy_hold`), and the token then works unchanged.
//!
//! The counter on the grant is the newest one handed out. A token at that counter, or above it
//! (issued by a hub whose copy is older), is spent now and answered with the next. One just below
//! it, inside the grace window, is a client retrying a reply that never arrived: it gets one more
//! pair. Anything older is a copy somewhere else, and ends the grant.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

use super::{
    REFRESH_PREFIX, REUSE_GRACE_SECS, Refresh, hash_key_material, issue_tokens, revoke_grant,
};

const CONTEXT: &str = "hq/connector-refresh/1";

/// A fresh key for a grant: 32 random bytes as hex.
pub(super) fn new_key() -> String {
    hash_key_material().to_hex().to_string()
}

fn mac(key_hex: &str, grant_id: &str, counter: i64) -> Option<blake3::Hash> {
    let key = blake3::Hash::from_hex(key_hex).ok()?;
    Some(blake3::keyed_hash(
        key.as_bytes(),
        format!("{CONTEXT}|{grant_id}|{counter}").as_bytes(),
    ))
}

/// The token for `counter` on a grant.
pub(super) fn token(key_hex: &str, grant_id: &str, counter: i64) -> String {
    let tag = mac(key_hex, grant_id, counter).map_or_else(String::new, |m| m.to_hex().to_string());
    format!("{REFRESH_PREFIX}{grant_id}.{counter}.{tag}")
}

/// A token's claims, not yet checked against the grant's key.
pub(super) struct Parsed {
    pub(super) grant_id: String,
    counter: i64,
    tag: blake3::Hash,
}

pub(super) fn parse(token: &str) -> Option<Parsed> {
    let rest = token.strip_prefix(REFRESH_PREFIX)?;
    let mut parts = rest.rsplitn(3, '.');
    let tag = blake3::Hash::from_hex(parts.next()?).ok()?;
    let counter: i64 = parts.next()?.parse().ok()?;
    let grant_id = parts.next()?;
    (grant_id.starts_with("grant-") && counter > 0).then(|| Parsed {
        grant_id: grant_id.to_string(),
        counter,
        tag,
    })
}

struct State {
    client_id: String,
    resource: String,
    scope: String,
    revoked: bool,
    key: Option<String>,
    counter: i64,
    refreshed_at: i64,
    replayed: Option<i64>,
    held: bool,
}

fn load(conn: &Connection, grant_id: &str) -> Result<Option<State>> {
    Ok(conn
        .query_row(
            "SELECT client_id, resource, scope, revoked_at IS NOT NULL, refresh_key,
                    refresh_counter, refresh_at, replayed_counter, hold IS NOT NULL
             FROM mcp_oauth_grants WHERE id = ?1",
            params![grant_id],
            |r| {
                Ok(State {
                    client_id: r.get(0)?,
                    resource: r.get(1)?,
                    scope: r.get(2)?,
                    revoked: r.get(3)?,
                    key: r.get(4)?,
                    counter: r.get(5)?,
                    refreshed_at: r.get(6)?,
                    replayed: r.get(7)?,
                    held: r.get(8)?,
                })
            },
        )
        .optional()?)
}

/// The grant's key, made on first use for a grant that predates signed tokens.
pub(super) fn grant_key(conn: &Connection, grant_id: &str) -> Result<String> {
    conn.execute(
        "UPDATE mcp_oauth_grants SET refresh_key = ?2 WHERE id = ?1 AND refresh_key IS NULL",
        params![grant_id, new_key()],
    )?;
    Ok(conn.query_row(
        "SELECT refresh_key FROM mcp_oauth_grants WHERE id = ?1",
        params![grant_id],
        |r| r.get(0),
    )?)
}

/// The newest counter handed out for a grant.
pub(super) fn current(conn: &Connection, grant_id: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT refresh_counter FROM mcp_oauth_grants WHERE id = ?1",
        params![grant_id],
        |r| r.get(0),
    )?)
}

/// Moves a grant's counter from `expected` to `new`. False when another request got there first,
/// which is how two refreshes with one token never both win.
pub(super) fn advance(
    conn: &Connection,
    grant_id: &str,
    expected: i64,
    new: i64,
    now: i64,
    replayed: Option<i64>,
) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE mcp_oauth_grants
            SET refresh_counter = ?3, refresh_at = ?4,
                replayed_counter = COALESCE(?5, replayed_counter)
          WHERE id = ?1 AND refresh_counter = ?2",
        params![grant_id, expected, new, now, replayed],
    )?;
    Ok(changed == 1)
}

/// Whether `parsed` carries a valid tag for its grant. The comparison does not leak where it
/// differs (`blake3::Hash` compares in constant time).
fn genuine(state: &State, parsed: &Parsed) -> bool {
    state
        .key
        .as_deref()
        .and_then(|k| mac(k, &parsed.grant_id, parsed.counter))
        .is_some_and(|want| want == parsed.tag)
}

/// The grant a signed token belongs to, when its tag checks out.
pub(super) fn grant_of(conn: &Connection, parsed: &Parsed) -> Result<Option<String>> {
    Ok(load(conn, &parsed.grant_id)?
        .filter(|s| genuine(s, parsed))
        .map(|_| parsed.grant_id.clone()))
}

pub(super) fn refresh(
    conn: &Connection,
    parsed: &Parsed,
    client_id: &str,
    resource: Option<&str>,
    now: i64,
) -> Result<Refresh> {
    let Some(state) = load(conn, &parsed.grant_id)? else {
        return Ok(Refresh::Refused);
    };
    if !genuine(&state, parsed) || state.revoked {
        return Ok(Refresh::Refused);
    }
    let n = parsed.counter;
    let within_grace = now - state.refreshed_at <= REUSE_GRACE_SECS;
    let usable = state.client_id == client_id && resource.is_none_or(|r| r == state.resource);
    // Before any counting: a held grant's counter comes from a copy and is not judged against.
    if state.held && usable {
        return Ok(Refresh::Held {
            grant_id: parsed.grant_id.clone(),
        });
    }
    // What this token is: the next one to spend, or a retry of the one just spent, or an old copy.
    let (next, replay) = if n >= state.counter {
        (n + 1, None)
    } else if state.replayed == Some(n) {
        return Ok(if within_grace {
            Refresh::Refused
        } else {
            reuse(conn, &parsed.grant_id, now)?
        });
    } else if n == state.counter - 1 && within_grace {
        (state.counter + 1, Some(n))
    } else {
        return reuse(conn, &parsed.grant_id, now);
    };
    if !usable {
        return Ok(Refresh::Refused);
    }
    let tx = crate::write_tx::immediate(conn)?;
    if !advance(&tx, &parsed.grant_id, state.counter, next, now, replay)? {
        return Ok(Refresh::Refused);
    }
    let pair = issue_tokens(&tx, &parsed.grant_id, &state.scope, now, next)?;
    tx.commit()?;
    Ok(Refresh::Issued(pair))
}

fn reuse(conn: &Connection, grant_id: &str, now: i64) -> Result<Refresh> {
    revoke_grant(conn, grant_id, "refresh token used twice", now)?;
    Ok(Refresh::Reused {
        grant_id: grant_id.to_string(),
    })
}
