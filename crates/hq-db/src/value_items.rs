use anyhow::Result;
use chrono::{DateTime, Utc};
use hq_core::types::{
    DEVICE_ONLY_SOURCES, DIGEST_SOURCES, NUDGE_DAILY_CAP, TIP_DAILY_CAP, TIP_SOURCES, ValueItem,
    ValueKind, ValueState,
};
use rusqlite::{OptionalExtension, Row, params};

use crate::Database;

const COLS: &str = "id, source_task, kind, title, body, artifact_path, score, dedup_key, \
                    state, created_at, routed_at, delivered_at, engaged_at, expires_at, engagement, link, owner_only";

fn ts(dt: &DateTime<Utc>) -> String {
    dt.to_rfc3339()
}

fn opt_ts(o: &Option<DateTime<Utc>>) -> Option<String> {
    o.as_ref().map(ts)
}

fn parse_ts(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

fn parse_opt_ts(o: Option<String>) -> Option<DateTime<Utc>> {
    o.map(|s| parse_ts(&s))
}

fn row_to_item(r: &Row) -> rusqlite::Result<ValueItem> {
    let kind_s: String = r.get(2)?;
    let state_s: String = r.get(8)?;
    Ok(ValueItem {
        id: r.get(0)?,
        source_task: r.get(1)?,
        kind: ValueKind::from_str(&kind_s).unwrap_or(ValueKind::Fyi),
        title: r.get(3)?,
        body: r.get(4)?,
        artifact_path: r.get(5)?,
        score: r.get(6)?,
        dedup_key: r.get(7)?,
        state: ValueState::from_str(&state_s).unwrap_or(ValueState::Pending),
        created_at: parse_ts(&r.get::<_, String>(9)?),
        routed_at: parse_opt_ts(r.get::<_, Option<String>>(10)?),
        delivered_at: parse_opt_ts(r.get::<_, Option<String>>(11)?),
        engaged_at: parse_opt_ts(r.get::<_, Option<String>>(12)?),
        expires_at: parse_opt_ts(r.get::<_, Option<String>>(13)?),
        engagement: r.get(14)?,
        link: r.get(15)?,
        owner_only: r.get::<_, i64>(16)? != 0,
    })
}

/// Raw insert. Prefer `emit` which applies dedup.
pub fn insert(db: &Database, item: &ValueItem) -> Result<()> {
    db.with_conn(|c| insert_on(c, item))
}

/// [`insert`] on a connection the caller holds, so it can share a transaction.
pub fn insert_on(c: &rusqlite::Connection, item: &ValueItem) -> Result<()> {
    c.execute(
        "INSERT INTO value_items (id, source_task, kind, title, body, artifact_path, score, \
         dedup_key, state, created_at, routed_at, delivered_at, engaged_at, expires_at, engagement, link, owner_only) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
        params![
            item.id,
            item.source_task,
            item.kind.as_str(),
            item.title,
            item.body,
            item.artifact_path,
            item.score,
            item.dedup_key,
            item.state.as_str(),
            ts(&item.created_at),
            opt_ts(&item.routed_at),
            opt_ts(&item.delivered_at),
            opt_ts(&item.engaged_at),
            opt_ts(&item.expires_at),
            item.engagement,
            item.link,
            item.owner_only,
        ],
    )?;
    Ok(())
}

/// Return an active (pending/routed/delivered) item sharing (kind, dedup_key), if any.
pub fn find_active_by_dedup(
    db: &Database,
    kind: ValueKind,
    dedup_key: &str,
) -> Result<Option<ValueItem>> {
    db.with_conn(|c| {
        // 'dismissed' counts as claiming the key too: an operator explicitly
        // dismissing an item is a decision that this content isn't worth
        // surfacing, and `emit`'s dedup collapse must honor that rather than
        // let the same producer re-insert an identical row next cycle (see
        // FEATURE-REQUESTS.md FR-001a's "survives a daemon cycle without
        // immediate regeneration" criterion). 'expired' stays excluded —
        // TTL expiry is not a rejection, and should still allow a fresh item
        // to surface later if the underlying condition recurs.
        let sql = format!(
            "SELECT {COLS} FROM value_items \
             WHERE kind = ?1 AND dedup_key = ?2 \
             AND state IN ('pending','routed','delivered','dismissed') LIMIT 1"
        );
        let item = c
            .query_row(&sql, params![kind.as_str(), dedup_key], row_to_item)
            .optional()?;
        Ok(item)
    })
}

/// Expire the open items from `source_task` under any other key: a producer keyed by day uses
/// this so yesterday's card does not stack under today's. Expired, not dismissed: the owner
/// decided nothing.
pub fn expire_superseded(db: &Database, source_task: &str, keep_key: &str) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE value_items SET state = 'expired' \
             WHERE source_task = ?1 AND dedup_key IS NOT ?2 \
               AND state IN ('pending','routed','delivered')",
            params![source_task, keep_key],
        )?)
    })
}

/// [`expire_superseded`] for a producer that keeps one line per subject: only the open items whose
/// key starts with `prefix` make way for `keep_key`.
pub fn expire_older(
    db: &Database,
    source_task: &str,
    prefix: &str,
    keep_key: &str,
) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE value_items SET state = 'expired' \
             WHERE source_task = ?1 AND substr(dedup_key, 1, length(?2)) = ?2 \
               AND dedup_key <> ?3 AND state IN ('pending','routed','delivered')",
            params![source_task, prefix, keep_key],
        )?)
    })
}

/// Canonical emit: atomically insert unless an active or dismissed item with
/// the same (kind, dedup_key) already exists, in which case collapse (skip).
/// Housekeeping nudges and digests share one budget of [`NUDGE_DAILY_CAP`] per rolling
/// 24 hours, of which tips and digests about habits ([`TIP_SOURCES`]) may use [`TIP_DAILY_CAP`],
/// and a source the owner keeps leaving unread stops for a while ([`crate::nudge_backoff`]).
/// Past a limit the item is dropped, not queued, so a producer that retries on its own
/// schedule says it again later, and the drop is counted in the nudge ledger under its rule.
/// Items the owner has to answer are never held back. Best-effort callers ignore the result.
pub fn emit(db: &Database, item: &ValueItem) -> Result<()> {
    db.with_conn(|c| {
        let tx = rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
        if item.counts_against_nudge_budget()
            && let Some(rule) = held_back(&tx, &item.source_task)?
        {
            tracing::debug!(
                source = %item.source_task,
                rule,
                "inbox nudge held back; item not raised"
            );
            crate::nudge_ledger::record_throttled(
                &tx,
                &item.source_task,
                crate::nudge_ledger::Outcome::Withheld,
                rule,
                Utc::now().timestamp(),
                HELD_LEDGER_WINDOW_SECS,
            )?;
            tx.commit()?;
            return Ok(());
        }
        if let Some(key) = &item.dedup_key {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM value_items \
                 WHERE kind = ?1 AND dedup_key = ?2 \
                 AND state IN ('pending','routed','delivered','dismissed'))",
                params![item.kind.as_str(), key],
                |r| r.get(0),
            )?;
            if exists {
                return Ok(());
            }
        }
        insert_on(&tx, item)?;
        tx.commit()?;
        Ok(())
    })
}

/// A producer that retries every pass is written to the nudge ledger once per this long.
const HELD_LEDGER_WINDOW_SECS: i64 = 6 * 3600;

/// Why a housekeeping item from `source` may not be raised now, if it may not: `daily_cap` (the
/// whole budget is spent), `tip_cap` (a tip, and the tips' share is spent) or `ignored` (the owner
/// has left the last few of this source unread).
fn held_back(c: &rusqlite::Connection, source: &str) -> Result<Option<&'static str>> {
    if budget_used(c, None)? >= NUDGE_DAILY_CAP {
        return Ok(Some("daily_cap"));
    }
    if TIP_SOURCES.contains(&source) && budget_used(c, Some(TIP_SOURCES))? >= TIP_DAILY_CAP {
        return Ok(Some("tip_cap"));
    }
    if crate::nudge_backoff::backed_off(c, source, Utc::now())? {
        return Ok(Some("ignored"));
    }
    Ok(None)
}

/// How many housekeeping nudges raised in the last 24 hours came from `only` (every budgeted
/// source when `None`). Dismissed and expired ones count: the budget is about what was raised, not
/// what is still open.
fn budget_used(c: &rusqlite::Connection, only: Option<&[&str]>) -> Result<usize> {
    let since = ts(&(Utc::now() - chrono::Duration::hours(24)));
    let sources: Vec<&str> = match only {
        Some(list) => list.to_vec(),
        None => DEVICE_ONLY_SOURCES
            .iter()
            .chain(DIGEST_SOURCES)
            .copied()
            .filter(|s| hq_core::types::is_budgeted_source(s))
            .collect(),
    };
    let marks = vec!["?"; sources.len()].join(",");
    let sql = format!(
        "SELECT COUNT(*) FROM value_items WHERE created_at >= ? AND owner_only = 0 \
         AND kind NOT IN ('proposal','action_needed') AND source_task IN ({marks})"
    );
    let mut args: Vec<&dyn rusqlite::ToSql> = vec![&since];
    args.extend(sources.iter().map(|s| s as &dyn rusqlite::ToSql));
    let n: i64 = c.query_row(&sql, args.as_slice(), |r| r.get(0))?;
    Ok(n as usize)
}

/// Dismiss every open item from `source_task` carrying `dedup_key` (never deletes).
/// Runs on a caller-held connection so it can share a transaction.
pub fn dismiss_open_by_dedup_on(
    c: &rusqlite::Connection,
    source_task: &str,
    dedup_key: &str,
) -> Result<usize> {
    let n = c.execute(
        "UPDATE value_items \
         SET state = 'dismissed', \
             engagement = COALESCE(engagement, 'dismissed'), \
             engaged_at = COALESCE(engaged_at, ?3), \
             engagement_mac = NULL \
         WHERE source_task = ?1 AND dedup_key = ?2 \
           AND state IN ('pending', 'routed', 'delivered')",
        params![source_task, dedup_key, ts(&Utc::now())],
    )?;
    Ok(n)
}

/// Open the vault database and emit. For producers that only hold a vault path.
pub fn emit_at(vault_path: &std::path::Path, item: &ValueItem) -> Result<()> {
    let db_path = vault_path.join("_data").join("vault.db");
    let db = Database::open(&db_path)?;
    emit(&db, item)
}

pub fn list_by_state(db: &Database, state: ValueState) -> Result<Vec<ValueItem>> {
    db.with_conn(|c| {
        let sql = format!(
            "SELECT {COLS} FROM value_items WHERE state = ?1 ORDER BY score DESC, created_at ASC"
        );
        let mut stmt = c.prepare(&sql)?;
        let rows = stmt
            .query_map(params![state.as_str()], row_to_item)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

pub fn set_delivered(db: &Database, id: &str) -> Result<()> {
    db.with_conn(|c| {
        let now = ts(&Utc::now());
        c.execute(
            "UPDATE value_items SET state='delivered', routed_at=COALESCE(routed_at, ?2), delivered_at=?2 WHERE id=?1",
            params![id, now],
        )?;
        Ok(())
    })
}

/// Mark every pending item delivered, in one statement. Returns how many changed.
pub fn set_all_pending_delivered(db: &Database) -> Result<usize> {
    db.with_conn(|c| {
        let now = ts(&Utc::now());
        Ok(c.execute(
            "UPDATE value_items SET state='delivered', routed_at=COALESCE(routed_at, ?1), delivered_at=?1
             WHERE state='pending'",
            params![now],
        )?)
    })
}

/// Runs `f` as one unit with the state change it follows: an error undoes all of it, so a decline
/// never stands while a rule it should have removed survives.
fn atomically<T>(c: &rusqlite::Connection, f: impl FnOnce() -> Result<T>) -> Result<T> {
    crate::write_tx::atomically(c, "decline_unit", f)
}

/// A decline of `id` on any channel: the rule its card was about goes (`approval_rules::on_decline`)
/// in the same unit as the state change. Fails closed: the error comes back and the decline is
/// undone, so the owner can say No again.
fn decline_removes_rules(c: &rusqlite::Connection, id: &str, now: &DateTime<Utc>) -> Result<()> {
    crate::approval_rules::decline_for_item_on(c, id, now.timestamp())
}

/// Record engagement on the one delivered item whose id starts with `token`, the short ref a
/// chat button or a typed `approve <token>` carries. Returns true if a row matched. `outcome` is
/// "approved" or "dismissed". A token that matches more than one delivered item is refused
/// rather than answering all of them: an approval approves exactly one request.
pub fn record_engagement_by_token(db: &Database, token: &str, outcome: &str) -> Result<bool> {
    // A short or wildcard-only token must never become "match every delivered row".
    if token.len() < MIN_ID_PREFIX_LEN {
        return Ok(false);
    }
    let state = if outcome == "approved" {
        "engaged"
    } else {
        "dismissed"
    };
    db.with_conn(|c| {
        let pattern = format!("{}%", escape_like(token));
        let ids = matching_ids(c, &pattern, "delivered")?;
        let [id] = ids.as_slice() else {
            if ids.len() > 1 {
                anyhow::bail!(
                    "'{token}' matches {} items; use the full id from the inbox",
                    ids.len()
                );
            }
            return Ok(false);
        };
        let now = Utc::now();
        atomically(c, || {
            if state == "engaged" && crate::approval_requests::lapse_if_late_on(c, id, &now)? {
                return Ok(false);
            }
            let n = c.execute(
                "UPDATE value_items SET state=?3, engagement=?2, engaged_at=?4, engagement_mac=NULL \
                 WHERE id = ?1 AND state='delivered'",
                params![id, outcome, state, ts(&now)],
            )?;
            if n > 0 {
                if state == "engaged" {
                    sign_approval(c, id)?;
                }
                let verdict = if state == "engaged" {
                    crate::approval_decisions::Verdict::Approved
                } else {
                    decline_removes_rules(c, id, &now)?;
                    crate::approval_decisions::Verdict::Declined
                };
                let _ =
                    crate::approval_decisions::record_for_item_on(c, id, verdict, "token", &now);
            }
            Ok(n > 0)
        })
    })
}

/// How answering one item by its exact id went ([`answer_by_id`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answered {
    /// The item was waiting and now carries the answer; an approval is signed.
    Recorded,
    /// The item already carried this same answer. Nothing was written.
    AlreadySo,
    /// The item was answered the other way, expired, or its approval was spent. Nothing was
    /// written, so a spent approval is never re-armed.
    Settled(ValueState),
    NotFound,
}

/// Answer the one item whose id is exactly `id`, while it waits (pending, routed or delivered).
/// A yes to a permission request whose time has run out is not recorded: it could never be spent,
/// so the item reads as expired instead ([`crate::approval_requests`]). A no is always taken.
/// `outcome` is "approved" (signed with the install key, like every other owner approval) or
/// "dismissed". The web inbox and the phone send the full id, so no prefix is ever matched here.
pub fn answer_by_id(db: &Database, id: &str, outcome: &str) -> Result<Answered> {
    let state = match outcome {
        "approved" => ValueState::Engaged,
        "dismissed" => ValueState::Dismissed,
        other => anyhow::bail!("unknown outcome '{other}'"),
    };
    db.with_conn(|c| {
        let now = Utc::now();
        let recorded = atomically(c, || {
            if state == ValueState::Engaged
                && crate::approval_requests::lapse_if_late_on(c, id, &now)?
            {
                return Ok(false);
            }
            let n = c.execute(
                "UPDATE value_items SET state=?2, engagement=?3, engaged_at=?4, engagement_mac=NULL \
                 WHERE id = ?1 AND state IN ('pending','routed','delivered')",
                params![id, state.as_str(), outcome, ts(&now)],
            )?;
            if n > 0 {
                if state == ValueState::Engaged {
                    sign_approval(c, id)?;
                }
                let verdict = if state == ValueState::Engaged {
                    crate::approval_decisions::Verdict::Approved
                } else {
                    decline_removes_rules(c, id, &now)?;
                    crate::approval_decisions::Verdict::Declined
                };
                let _ =
                    crate::approval_decisions::record_for_item_on(c, id, verdict, "inbox", &now);
            }
            Ok(n > 0)
        })?;
        if recorded {
            return Ok(Answered::Recorded);
        }
        let current: Option<(String, Option<String>)> = c
            .query_row(
                "SELECT state, engagement FROM value_items WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((current, engagement)) = current else {
            return Ok(Answered::NotFound);
        };
        let current = ValueState::from_str(&current).unwrap_or(ValueState::Expired);
        // A spent approval reads `used`: approving it again is not "already so", it is over.
        Ok(
            if current == state && engagement.as_deref() == Some(outcome) {
                Answered::AlreadySo
            } else {
                Answered::Settled(current)
            },
        )
    })
}

/// Ids matching `pattern` whose state is in `states` (a pre-quoted list body).
fn matching_ids(c: &rusqlite::Connection, pattern: &str, states: &str) -> Result<Vec<String>> {
    // `states` is only ever one of this file's own literals.
    let sql = format!(
        "SELECT id FROM value_items WHERE id LIKE ?1 ESCAPE '\\' AND state IN ('{states}')"
    );
    let mut stmt = c.prepare(&sql)?;
    let ids = stmt
        .query_map(params![pattern], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids)
}

/// Signs one approved item with the per-install key. A yes that lets something run counts only when
/// it is signed, so when the key cannot be read the error comes back and the caller undoes the
/// answer: the owner is told, instead of seeing "approved" on a call that never runs. Any other
/// item stands unsigned, since nothing reads its signature.
fn sign_approval(c: &rusqlite::Connection, id: &str) -> Result<()> {
    let key = match hq_core::approval_key::load_or_create_key() {
        Ok(key) => key,
        Err(e) if crate::approval_requests::is_permission_on(c, id)? => {
            anyhow::bail!(
                "HQ could not sign your approval, so it was not recorded and nothing ran: {e:#}"
            );
        }
        Err(e) => {
            tracing::warn!(error = %e, "approval key unavailable; an answer stays unsigned");
            return Ok(());
        }
    };
    let dedup_key: Option<String> = c.query_row(
        "SELECT dedup_key FROM value_items WHERE id = ?1",
        params![id],
        |r| r.get(0),
    )?;
    let mac = hq_core::approval_key::hmac_hex(
        &key,
        &hq_core::approval_key::value_approval_message(id, dedup_key.as_deref()),
    );
    c.execute(
        "UPDATE value_items SET engagement_mac = ?2 WHERE id = ?1",
        params![id, mac],
    )?;
    Ok(())
}

/// True when the newest item with this dedup key was approved through a code
/// path that holds the install key (chat button, web UI, `hq queue approve`).
pub fn is_signed_approval(db: &Database, dedup_key: &str) -> Result<bool> {
    let Ok(key) = hq_core::approval_key::load_or_create_key() else {
        return Ok(false);
    };
    db.with_conn(|c| {
        let row: Option<(String, String, Option<String>)> = c
            .query_row(
                "SELECT id, state, engagement_mac FROM value_items WHERE dedup_key = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 1",
                params![dedup_key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        Ok(match row {
            Some((id, state, Some(mac))) if state == "engaged" => hq_core::approval_key::verify_hex(
                &key,
                &hq_core::approval_key::value_approval_message(&id, Some(dedup_key)),
                &mac,
            ),
            _ => false,
        })
    })
}

/// Engagement that marks a signed approval as spent by the one action it approved.
pub const ENGAGEMENT_USED: &str = "used";

/// The newest item with a dedup key, as an approval gate reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestEngagement {
    pub state: ValueState,
    pub engagement: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
}

/// State, engagement and expiry of the newest item with this dedup key, in any state.
pub fn latest_engagement_by_dedup(
    db: &Database,
    dedup_key: &str,
) -> Result<Option<LatestEngagement>> {
    db.with_conn(|c| latest_engagement_on(c, dedup_key))
}

/// Where one item stands, by its id.
pub fn engagement_by_id(db: &Database, id: &str) -> Result<Option<LatestEngagement>> {
    db.with_conn(|c| {
        engagement_where(
            c,
            "SELECT state, engagement, expires_at FROM value_items WHERE id = ?1",
            id,
        )
    })
}

/// [`latest_engagement_by_dedup`] on a connection the caller holds, for a look that has to share
/// a transaction with the write that follows it.
pub(crate) fn latest_engagement_on(
    c: &rusqlite::Connection,
    dedup_key: &str,
) -> Result<Option<LatestEngagement>> {
    engagement_where(
        c,
        "SELECT state, engagement, expires_at FROM value_items WHERE dedup_key = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 1",
        dedup_key,
    )
}

/// One row of `state, engagement, expires_at`, found by `value`.
fn engagement_where(
    c: &rusqlite::Connection,
    sql: &str,
    value: &str,
) -> Result<Option<LatestEngagement>> {
    let row: Option<(String, Option<String>, Option<String>)> = c
        .query_row(sql, params![value], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    Ok(row.and_then(|(s, engagement, exp)| {
        ValueState::from_str(&s).map(|state| LatestEngagement {
            state,
            engagement,
            expires_at: parse_opt_ts(exp),
        })
    }))
}

/// Where the newest request with one dedup key stands, for a producer deciding whether to ask
/// the owner (again).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestState {
    /// No live request: send one.
    Ask,
    Wait,
    Declined,
}

impl RequestState {
    /// An expired request, answered or not, is asked again: the owner may have missed it, and a
    /// decline lasts as long as the request does. A spent approval is asked again too.
    pub fn from_latest(latest: Option<LatestEngagement>, now: DateTime<Utc>) -> Self {
        let Some(latest) = latest else {
            return Self::Ask;
        };
        if latest.expires_at.is_some_and(|at| at <= now) {
            return Self::Ask;
        }
        let spent = latest.engagement.as_deref() == Some(ENGAGEMENT_USED);
        match latest.state {
            ValueState::Engaged if spent => Self::Ask,
            ValueState::Expired => Self::Ask,
            ValueState::Dismissed => Self::Declined,
            _ => Self::Wait,
        }
    }
}

/// Where the owner's approval for one dedup key stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalGate {
    /// A signed approval was there and this call spent it.
    Run,
    /// Nothing to spend: ask, keep waiting, or report the decline.
    Pending(RequestState),
}

/// Reads where the approval for `dedup_key` stands, spending a signed approval when one is
/// there, so each approval lets exactly one call through.
pub fn approval_gate(db: &Database, dedup_key: &str) -> Result<ApprovalGate> {
    let latest = latest_engagement_by_dedup(db, dedup_key)?;
    if consume_approval(db, dedup_key)? {
        return Ok(ApprovalGate::Run);
    }
    Ok(ApprovalGate::Pending(RequestState::from_latest(
        latest,
        Utc::now(),
    )))
}

/// Items still waiting on the owner whose dedup key starts with `prefix` and that have not
/// expired, for a producer that caps how many it has open at once.
pub fn count_waiting_with_prefix(db: &Database, prefix: &str) -> Result<i64> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM value_items
             WHERE dedup_key LIKE ?1 ESCAPE '\\' AND state IN ('pending','routed','delivered')
               AND (expires_at IS NULL OR expires_at > ?2)",
            params![format!("{}%", escape_like(prefix)), ts(&Utc::now())],
            |r| r.get(0),
        )?)
    })
}

/// The dedup keys [`count_waiting_with_prefix`] counts, for a caller that asks about many prefixes.
pub fn waiting_keys_with_prefix(db: &Database, prefix: &str) -> Result<Vec<String>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT dedup_key FROM value_items
             WHERE dedup_key LIKE ?1 ESCAPE '\\' AND state IN ('pending','routed','delivered')
               AND (expires_at IS NULL OR expires_at > ?2)",
        )?;
        let like = format!("{}%", escape_like(prefix));
        let rows = stmt.query_map(params![like, ts(&Utc::now())], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

/// Whether a request under `prefix` made at or after `since` waits for the owner, one of a parked
/// call included.
pub fn waits_since(db: &Database, prefix: &str, since: DateTime<Utc>) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS (SELECT 1 FROM value_items
             WHERE dedup_key LIKE ?1 ESCAPE '\\' AND state IN ('pending','routed','delivered')
               AND (expires_at IS NULL OR expires_at > ?2) AND created_at >= ?3)",
            params![
                format!("{}%", escape_like(prefix)),
                ts(&Utc::now()),
                ts(&since)
            ],
            |r| r.get(0),
        )?)
    })
}

/// Like [`count_waiting_with_prefix`], counting only requests created at or after `since`. A request
/// nobody answered for hours is an owner who is away, not a model in a loop. A request whose call
/// is parked (`parked_calls`) is part of a running job, not of a loop, and is not counted.
pub fn count_waiting_since_with_prefix(
    db: &Database,
    prefix: &str,
    since: DateTime<Utc>,
) -> Result<i64> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM value_items
             WHERE dedup_key LIKE ?1 ESCAPE '\\' AND state IN ('pending','routed','delivered')
               AND (expires_at IS NULL OR expires_at > ?2) AND created_at >= ?3
               AND dedup_key NOT IN (SELECT dedup_key FROM parked_calls WHERE status IN ('parked','resuming'))",
            params![
                format!("{}%", escape_like(prefix)),
                ts(&Utc::now()),
                ts(&since)
            ],
            |r| r.get(0),
        )?)
    })
}

/// Retires the oldest request still waiting under `prefix` (created at or after `since`) when it
/// was created at or before `older_than`, so a newer one can take its place. A parked call's request
/// is never the one retired. Retiring is not the
/// owner's dismissal and spends no approval. True if one was retired.
pub fn retire_oldest_waiting_since_with_prefix(
    db: &Database,
    prefix: &str,
    since: DateTime<Utc>,
    older_than: DateTime<Utc>,
) -> Result<bool> {
    db.with_conn(|c| {
        let now = Utc::now();
        let target: Option<String> = c
            .query_row(
                "SELECT id FROM value_items
                 WHERE created_at <= ?4 AND id = (
                   SELECT id FROM value_items
                   WHERE dedup_key LIKE ?1 ESCAPE '\\' AND state IN ('pending','routed','delivered')
                     AND (expires_at IS NULL OR expires_at > ?2) AND created_at >= ?3
                     AND dedup_key NOT IN (SELECT dedup_key FROM parked_calls WHERE status IN ('parked','resuming'))
                   ORDER BY created_at LIMIT 1)",
                params![
                    format!("{}%", escape_like(prefix)),
                    ts(&now),
                    ts(&since),
                    ts(&older_than)
                ],
                |r| r.get(0),
            )
            .optional()?;
        let Some(id) = target else {
            return Ok(false);
        };
        let n = c.execute(
            "UPDATE value_items SET state='expired'
             WHERE id = ?1 AND state IN ('pending','routed','delivered')",
            params![id],
        )?;
        if n > 0 {
            let _ = crate::approval_decisions::record_for_item_on(
                c,
                &id,
                crate::approval_decisions::Verdict::Expired,
                "retired",
                &now,
            );
        }
        Ok(n > 0)
    })
}

/// The creation time and id of the oldest request still waiting under `prefix`.
pub fn oldest_waiting_with_prefix(db: &Database, prefix: &str) -> Result<Option<(String, String)>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT created_at, id FROM value_items
             WHERE dedup_key LIKE ?1 ESCAPE '\\' AND state IN ('pending','routed','delivered')
               AND (expires_at IS NULL OR expires_at > ?2)
             ORDER BY created_at LIMIT 1",
            params![format!("{}%", escape_like(prefix)), ts(&Utc::now())],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
    })
}

/// Spends the newest signed approval for `dedup_key`: true for the one caller that may act on
/// it, false when there is none or it was already spent.
pub fn consume_approval(db: &Database, dedup_key: &str) -> Result<bool> {
    if !is_signed_approval(db, dedup_key)? {
        return Ok(false);
    }
    db.with_conn(|c| {
        let n = c.execute(
            "UPDATE value_items SET engagement = ?2
             WHERE id = (SELECT id FROM value_items WHERE dedup_key = ?1
                         ORDER BY created_at DESC, rowid DESC LIMIT 1)
               AND state = 'engaged' AND engagement = 'approved'
               AND (expires_at IS NULL OR expires_at > ?3)",
            params![dedup_key, ENGAGEMENT_USED, ts(&Utc::now())],
        )?;
        Ok(n == 1)
    })
}

/// The id and expiry of the newest item with this dedup key, in any state.
pub fn latest_item_by_dedup(
    db: &Database,
    dedup_key: &str,
) -> Result<Option<(String, Option<DateTime<Utc>>)>> {
    db.with_conn(|c| {
        let row: Option<(String, Option<String>)> = c
            .query_row(
                "SELECT id, expires_at FROM value_items WHERE dedup_key = ?1
                 ORDER BY created_at DESC, rowid DESC LIMIT 1",
                params![dedup_key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.map(|(id, exp)| (id, parse_opt_ts(exp))))
    })
}

/// State of the newest item with this dedup key in any state, e.g. whether an
/// approval request was engaged or dismissed. `None` when never emitted.
pub fn latest_state_by_dedup(db: &Database, dedup_key: &str) -> Result<Option<ValueState>> {
    db.with_conn(|c| {
        let state: Option<String> = c
            .query_row(
                "SELECT state FROM value_items WHERE dedup_key = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 1",
                params![dedup_key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(state.and_then(|s| ValueState::from_str(&s)))
    })
}

/// Approve one active item (pending/routed/delivered) by id or id-prefix, for
/// operators without a chat relay (`hq queue approve`). Same length rule as
/// [`dismiss_by_id`]; a prefix that matches more than one active item is refused.
pub fn approve_by_id(db: &Database, id_or_token: &str) -> Result<bool> {
    if id_or_token.len() < MIN_ID_PREFIX_LEN {
        anyhow::bail!(
            "id/token '{id_or_token}' is too short (minimum {MIN_ID_PREFIX_LEN} characters)"
        );
    }
    db.with_conn(|c| {
        let pattern = format!("{}%", escape_like(id_or_token));
        let ids = matching_ids(c, &pattern, "pending','routed','delivered")?;
        let [id] = ids.as_slice() else {
            if ids.len() > 1 {
                anyhow::bail!(
                    "'{id_or_token}' matches {} items; give more of the id",
                    ids.len()
                );
            }
            return Ok(false);
        };
        let now = Utc::now();
        atomically(c, || {
            if crate::approval_requests::lapse_if_late_on(c, id, &now)? {
                return Ok(false);
            }
            let n = c.execute(
                "UPDATE value_items SET state='engaged', engagement='approved', engaged_at=?2, \
                 engagement_mac=NULL WHERE id = ?1 AND state IN ('pending','routed','delivered')",
                params![id, ts(&now)],
            )?;
            if n > 0 {
                sign_approval(c, id)?;
                let _ = crate::approval_decisions::record_for_item_on(
                    c,
                    id,
                    crate::approval_decisions::Verdict::Approved,
                    "cli",
                    &now,
                );
            }
            Ok(n > 0)
        })
    })
}

/// Puts an answered item back to waiting, because what the answer was for could not be done. The
/// owner then sees the card again and can answer again, instead of an "approved" nothing came of.
/// Only an answer given just now, and never a permission request: its approval may be spent.
pub fn reopen_answer(db: &Database, id: &str) -> Result<bool> {
    db.with_conn(|c| {
        if crate::approval_requests::is_permission_on(c, id)? {
            return Ok(false);
        }
        Ok(c.execute(
            "UPDATE value_items SET state='delivered', engagement=NULL, engaged_at=NULL, \
             engagement_mac=NULL WHERE id = ?1 AND state IN ('engaged','dismissed')",
            params![id],
        )? > 0)
    })
}

/// Retires one active item whose condition went away by itself (a host that answers again), so
/// it leaves the inbox without counting as the owner's dismissal. True if a row matched.
pub fn retire(db: &Database, id: &str) -> Result<bool> {
    db.with_conn(|c| {
        let now = Utc::now();
        let n = c.execute(
            "UPDATE value_items SET state='expired' \
             WHERE id = ?1 AND state IN ('pending','routed','delivered')",
            params![id],
        )?;
        if n > 0 {
            let _ = crate::approval_decisions::record_for_item_on(
                c,
                id,
                crate::approval_decisions::Verdict::Expired,
                "retired",
                &now,
            );
        }
        Ok(n > 0)
    })
}

/// Which producer wrote the item `id`, and its dedup key (empty when it has none). `None` when
/// there is no such item. For an answer that has to act on what the item was about.
pub fn source_and_key(db: &Database, id: &str) -> Result<Option<(String, String)>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT source_task, COALESCE(dedup_key, '') FROM value_items WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
    })
}

/// Whether any item, in any state, ever carried `dedup_key`. For a producer that must say a
/// thing at most once however the owner answered it.
pub fn any_with_dedup(db: &Database, dedup_key: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM value_items WHERE dedup_key = ?1)",
            params![dedup_key],
            |r| r.get(0),
        )?)
    })
}

/// Like [`any_with_dedup`], but only counts items written by one of `sources`, so another
/// producer's item with the same key cannot stand in for the supervisor's own.
pub fn any_with_dedup_from(db: &Database, dedup_key: &str, sources: &[&str]) -> Result<bool> {
    db.with_conn(|c| {
        let mut stmt = c.prepare("SELECT source_task FROM value_items WHERE dedup_key = ?1")?;
        let found = stmt
            .query_map(params![dedup_key], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(found.iter().any(|s| sources.contains(&s.as_str())))
    })
}

/// Retires every waiting item whose dedup key is `prefix` followed by a number: the alerts of
/// one session's blocks, once it is no longer blocked. Returns how many left the inbox.
pub fn retire_waiting_numbered(db: &Database, prefix: &str) -> Result<usize> {
    db.with_conn(|c| {
        let waiting: Vec<(String, String)> = c
            .prepare(
                "SELECT id, dedup_key FROM value_items
                 WHERE dedup_key LIKE ?1 ESCAPE '\\' AND state IN ('pending','routed','delivered')",
            )?
            .query_map(params![format!("{}%", escape_like(prefix))], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut retired = 0;
        for (id, key) in waiting {
            let rest = &key[prefix.len()..];
            if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            retired += c.execute(
                "UPDATE value_items SET state='expired' \
                 WHERE id = ?1 AND state IN ('pending','routed','delivered')",
                params![id],
            )?;
        }
        Ok(retired)
    })
}

/// Expire pending/routed items past their TTL, and every permission request past its own: nothing
/// can answer those any more. Other delivered items are kept for the ledger.
pub fn gc_expired(db: &Database) -> Result<usize> {
    db.with_conn(|c| {
        let now = Utc::now();
        let _ = crate::approval_decisions::record_expired_owner_approvals_on(c, &now);
        let lapsed = crate::approval_requests::lapse_due_on(c, &now)?;
        let n = c.execute(
            "UPDATE value_items SET state='expired' \
             WHERE expires_at IS NOT NULL AND expires_at < ?1 AND state IN ('pending','routed')",
            params![ts(&now)],
        )?;
        Ok(lapsed + n)
    })
}

/// List items, most-recent first, optionally filtered by state/kind. Used by
/// `hq queue list`, so there's no CLI-less path that requires raw SQL.
pub fn list_filtered(
    db: &Database,
    state: Option<ValueState>,
    kind: Option<ValueKind>,
    limit: usize,
) -> Result<Vec<ValueItem>> {
    db.with_conn(|c| {
        let mut clauses = Vec::new();
        if state.is_some() {
            clauses.push("state = ?1".to_string());
        }
        if kind.is_some() {
            clauses.push(format!("kind = ?{}", if state.is_some() { 2 } else { 1 }));
        }
        let where_clause = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };
        let sql = format!(
            "SELECT {COLS} FROM value_items {where_clause} ORDER BY created_at DESC LIMIT ?{}",
            clauses.len() + 1
        );
        let mut stmt = c.prepare(&sql)?;
        let rows = match (state, kind) {
            (Some(s), Some(k)) => stmt
                .query_map(params![s.as_str(), k.as_str(), limit as i64], row_to_item)?
                .collect::<rusqlite::Result<Vec<_>>>()?,
            (Some(s), None) => stmt
                .query_map(params![s.as_str(), limit as i64], row_to_item)?
                .collect::<rusqlite::Result<Vec<_>>>()?,
            (None, Some(k)) => stmt
                .query_map(params![k.as_str(), limit as i64], row_to_item)?
                .collect::<rusqlite::Result<Vec<_>>>()?,
            (None, None) => stmt
                .query_map(params![limit as i64], row_to_item)?
                .collect::<rusqlite::Result<Vec<_>>>()?,
        };
        Ok(rows)
    })
}

/// Count of items per state (all states, including terminal ones). Used by
/// `hq queue stats`.
pub fn count_by_state(db: &Database) -> Result<Vec<(String, i64)>> {
    db.with_conn(|c| {
        let mut stmt =
            c.prepare("SELECT state, COUNT(*) FROM value_items GROUP BY state ORDER BY state")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// Escape SQLite `LIKE` wildcards (`%`, `_`) in raw, externally-supplied text
/// so a prefix like `%` or `_` can't turn a targeted lookup into "match every
/// row". Pair with `LIKE ... ESCAPE '\'` at every call site — this must be
/// applied everywhere an id/token prefix reaches a `LIKE` clause, not just
/// the CLI path; `record_engagement_by_token` takes its token from a chat
/// button or message. The web inbox answers by exact id ([`answer_by_id`]).
fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// Minimum id-prefix length accepted by `dismiss_by_id`. IDs are UUIDs; this
/// is generous enough for a real 8-char delivery token while ruling out a
/// one- or two-character prefix that could match many rows at once.
const MIN_ID_PREFIX_LEN: usize = 4;

/// Undo a clear: puts a dismissed item back while the clear is at most `window_secs` old
/// (resolutions.md A6). Returns false when it is older, was answered instead, or is unknown.
pub fn restore_dismissed(db: &Database, id: &str, window_secs: i64) -> Result<bool> {
    db.with_conn(|c| {
        let n = c.execute(
            "UPDATE value_items SET state='delivered', engagement=NULL, engaged_at=NULL, cleared_at=NULL \
             WHERE id = ?1 AND state = 'dismissed' AND kind NOT IN ('action_needed', 'proposal') \
               AND julianday(engaged_at) >= julianday('now', ?2)",
            params![id, format!("-{window_secs} seconds")],
        )?;
        Ok(n > 0)
    })
}

/// How long a cleared agent-dialog notice can be put back from Done.
pub const CLEARED_DIALOG_RESTORE_DAYS: i64 = 30;

/// Puts back a cleared agent-dialog notice that was never answered, within `window_secs`. A request that
/// asks the owner a decision cannot come back this way (see `restore_dismissed`); a notice of an agent's open
/// dialog can, since clearing it answered nothing and sent the agent nothing. Returns false for any other
/// item, one answered since, or one cleared longer ago.
pub fn restore_cleared_dialog(db: &Database, id: &str, window_secs: i64) -> Result<bool> {
    db.with_conn(|c| {
        let n = c.execute(
            "UPDATE value_items SET state='delivered', engagement=NULL, engaged_at=NULL, cleared_at=NULL \
             WHERE id = ?1 AND state = 'dismissed' \
               AND EXISTS (SELECT 1 FROM dialog_alerts d WHERE d.item_id = ?1 AND d.answered_at IS NULL) \
               AND julianday(engaged_at) >= julianday('now', ?2)",
            params![id, format!("-{window_secs} seconds")],
        )?;
        Ok(n > 0)
    })
}

/// Dismiss one active item (pending/routed/delivered) by id or id-prefix (token). Returns true if
/// a row matched. A prefix shorter than [`MIN_ID_PREFIX_LEN`], or one that matches more than one
/// item, is refused rather than clearing everything it happens to match.
pub fn dismiss_by_id(db: &Database, id_or_token: &str) -> Result<bool> {
    if id_or_token.len() < MIN_ID_PREFIX_LEN {
        anyhow::bail!(
            "id/token '{id_or_token}' is too short (minimum {MIN_ID_PREFIX_LEN} characters) — \
             use `--all` to clear more than one item at a time"
        );
    }
    db.with_conn(|c| {
        let now = Utc::now();
        let pattern = format!("{}%", escape_like(id_or_token));
        atomically(c, || {
            let ids = matching_ids(c, &pattern, "pending','routed','delivered")?;
            if ids.len() > 1 {
                anyhow::bail!(
                    "'{id_or_token}' matches {} items; give more of the id",
                    ids.len()
                );
            }
            let n = c.execute(
                "UPDATE value_items SET state='dismissed', engaged_at=?2 \
                 WHERE id LIKE ?1 ESCAPE '\\' AND state IN ('pending','routed','delivered')",
                params![pattern, ts(&now)],
            )?;
            decline_each(c, &ids, "cli", &now)?;
            Ok(n > 0)
        })
    })
}

/// Bulk-dismiss active items, optionally scoped by kind and/or state. Always
/// restricted to pending/routed/delivered regardless of the `state` filter —
/// dismissing is a one-way transition out of the active set, never a way to
/// re-terminalize an already-engaged/dismissed/expired row (that would
/// destroy the engagement ledger). Returns rows affected.
pub fn dismiss_all(
    db: &Database,
    kind: Option<ValueKind>,
    state: Option<ValueState>,
) -> Result<usize> {
    db.with_conn(|c| {
        let now = Utc::now();
        let (state, kind) = (state.map(|s| s.as_str()), kind.map(|k| k.as_str()));
        // The same filter for the ids and the update, so each item dismissed is declined.
        let wanted = "state IN ('pending','routed','delivered') \
                      AND (?1 IS NULL OR state = ?1) AND (?2 IS NULL OR kind = ?2)";
        atomically(c, || {
            let ids: Vec<String> = c
                .prepare(&format!("SELECT id FROM value_items WHERE {wanted}"))?
                .query_map(params![state, kind], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let n = c.execute(
                &format!("UPDATE value_items SET state='dismissed', engaged_at=?3 WHERE {wanted}"),
                params![state, kind, ts(&now)],
            )?;
            decline_each(c, &ids, "cli", &now)?;
            Ok(n)
        })
    })
}

/// Each of `ids` was declined: its rule goes, then the decision is recorded (a failure to record
/// the decision never blocks the decline; a failure to remove a rule always does).
fn decline_each(
    c: &rusqlite::Connection,
    ids: &[String],
    how: &str,
    now: &DateTime<Utc>,
) -> Result<()> {
    for id in ids {
        decline_removes_rules(c, id, now)?;
        let _ = crate::approval_decisions::record_for_item_on(
            c,
            id,
            crate::approval_decisions::Verdict::Declined,
            how,
            now,
        );
    }
    Ok(())
}

/// Items created since `since` that no push dispatcher has taken yet, oldest first. Older
/// ones are left alone, so turning push on never replays a backlog.
pub fn list_unpushed(db: &Database, since: &DateTime<Utc>) -> Result<Vec<ValueItem>> {
    db.with_conn(|c| {
        let sql = format!(
            "SELECT {COLS} FROM value_items WHERE pushed_at IS NULL AND created_at >= ?1 \
             ORDER BY created_at ASC LIMIT 50"
        );
        let mut stmt = c.prepare(&sql)?;
        let rows = stmt
            .query_map(params![ts(since)], row_to_item)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// Takes `id` for pushing. Exactly one caller gets `true`, however many processes ask.
pub fn claim_push(db: &Database, id: &str) -> Result<bool> {
    db.with_conn(|c| {
        let n = c.execute(
            "UPDATE value_items SET pushed_at = ?2 WHERE id = ?1 AND pushed_at IS NULL",
            params![id, ts(&Utc::now())],
        )?;
        Ok(n == 1)
    })
}

/// Gives back a push nobody received, so a later pass sends it.
pub fn release_push(db: &Database, id: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE value_items SET pushed_at = NULL WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    })
}

/// How many items any of `sources` created since `since`.
pub fn count_from_sources_since(
    db: &Database,
    sources: &[&str],
    since: &DateTime<Utc>,
) -> Result<usize> {
    db.with_conn(|c| {
        let mut total = 0usize;
        for source in sources {
            let n: i64 = c.query_row(
                "SELECT COUNT(*) FROM value_items WHERE source_task = ?1 AND created_at >= ?2",
                params![source, ts(since)],
                |r| r.get(0),
            )?;
            total += n as usize;
        }
        Ok(total)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clear_is_undone_within_the_window_and_not_after() {
        let db = Database::open_memory().unwrap();
        let item = ValueItem::new("agent_notify", ValueKind::Fyi, "t", "b");
        emit(&db, &item).unwrap();
        assert!(dismiss_by_id(&db, &item.id).unwrap());
        assert!(restore_dismissed(&db, &item.id, 600).unwrap());
        assert!(
            !restore_dismissed(&db, &item.id, 600).unwrap(),
            "only a cleared item"
        );
        assert!(dismiss_by_id(&db, &item.id).unwrap());
        db.with_conn(|c| {
            c.execute(
                "UPDATE value_items SET engaged_at = datetime('now', '-11 minutes') WHERE id = ?1",
                params![item.id],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(!restore_dismissed(&db, &item.id, 600).unwrap(), "too late");
    }

    #[test]
    fn todays_queue_alert_expires_yesterdays_and_is_look_only() {
        let db = Database::open_memory().unwrap();
        let alert = |key: &str| {
            ValueItem::new("task_queue_alert", ValueKind::ActionNeeded, "t", "b")
                .with_dedup_key(key)
        };
        emit(&db, &alert("task-queue-alert-2000-01-01")).unwrap();
        let today = "task-queue-alert-2000-01-02";
        assert_eq!(
            expire_superseded(&db, "task_queue_alert", today).unwrap(),
            1
        );
        emit(&db, &alert(today)).unwrap();
        assert_eq!(
            expire_superseded(&db, "task_queue_alert", today).unwrap(),
            0
        );
        assert!(crate::inbox_prefs::is_notice(Some(today)));
    }

    #[test]
    fn a_line_per_subject_makes_way_for_its_own_next_day_only() {
        let db = Database::open_memory().unwrap();
        for key in ["due-tk_1-2026-11-07", "due-tk_12-2026-11-07"] {
            let item = ValueItem::new("due_reminder", ValueKind::Fyi, "t", "b");
            emit(&db, &item.with_dedup_key(key)).unwrap();
        }
        let expire = |keep: &str| expire_older(&db, "due_reminder", "due-tk_1-", keep).unwrap();
        assert_eq!(expire("due-tk_1-2026-11-07"), 0);
        assert_eq!(expire("due-tk_1-2026-11-08"), 1);
        assert_eq!(
            expire("due-tk_1-2026-11-08"),
            0,
            "the other task keeps its line"
        );
    }

    #[test]
    fn a_declined_approval_never_comes_back_through_undo() {
        let db = Database::open_memory().unwrap();
        let item = ValueItem::new("owner-approval", ValueKind::ActionNeeded, "t", "b");
        emit(&db, &item).unwrap();
        assert!(dismiss_by_id(&db, &item.id).unwrap());
        assert!(!restore_dismissed(&db, &item.id, 600).unwrap());
    }
    use hq_core::types::ValueKind;

    fn open_db() -> Database {
        Database::open_memory().unwrap()
    }

    #[test]
    fn only_key_signed_approvals_count_as_signed() {
        let db = open_db();
        let item = ValueItem::new("t", ValueKind::ActionNeeded, "a", "b").with_dedup_key("sg");
        let id = item.id.clone();
        emit(&db, &item).unwrap();
        assert!(!is_signed_approval(&db, "sg").unwrap());
        db.with_conn(|c| {
            c.execute(
                "UPDATE value_items SET state='engaged', engagement='approved' WHERE id=?1",
                params![id],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(
            !is_signed_approval(&db, "sg").unwrap(),
            "a hand-edited row has no signature"
        );
        db.with_conn(|c| {
            c.execute(
                "UPDATE value_items SET state='delivered', engagement=NULL WHERE id=?1",
                params![id],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(approve_by_id(&db, &id).unwrap());
        assert!(is_signed_approval(&db, "sg").unwrap());
        db.with_conn(|c| {
            c.execute(
                "UPDATE value_items SET engagement_mac='00' WHERE id=?1",
                params![id],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(
            !is_signed_approval(&db, "sg").unwrap(),
            "a wrong signature is refused"
        );
    }

    #[test]
    fn a_signed_approval_cannot_be_moved_to_another_dedup_key() {
        let db = open_db();
        let item =
            ValueItem::new("t", ValueKind::ActionNeeded, "a", "b").with_dedup_key("call:aaa");
        emit(&db, &item).unwrap();
        assert!(approve_by_id(&db, &item.id).unwrap());
        assert!(is_signed_approval(&db, "call:aaa").unwrap());
        db.with_conn(|c| {
            c.execute(
                "UPDATE value_items SET dedup_key='call:bbb' WHERE id=?1",
                params![item.id],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(
            !is_signed_approval(&db, "call:bbb").unwrap(),
            "the signature covers the key it was given for"
        );
        assert!(!consume_approval(&db, "call:bbb").unwrap());
    }

    #[test]
    fn a_signed_approval_is_spent_once_and_a_new_request_can_follow() {
        let db = open_db();
        let first = ValueItem::new("t", ValueKind::ActionNeeded, "a", "b").with_dedup_key("once");
        emit(&db, &first).unwrap();
        assert!(
            !consume_approval(&db, "once").unwrap(),
            "nothing approved yet"
        );
        assert!(approve_by_id(&db, &first.id).unwrap());
        assert!(consume_approval(&db, "once").unwrap());
        assert!(!consume_approval(&db, "once").unwrap(), "spent");
        let mut late =
            ValueItem::new("t", ValueKind::ActionNeeded, "a", "b").with_dedup_key("late");
        late.expires_at = Some(Utc::now() - chrono::Duration::minutes(1));
        insert(&db, &late).unwrap();
        db.with_conn(|c| {
            c.execute(
                "UPDATE value_items SET state='delivered' WHERE id=?1",
                params![late.id],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(approve_by_id(&db, &late.id).unwrap());
        assert!(
            !consume_approval(&db, "late").unwrap(),
            "an approval ends with its request"
        );
        let latest = latest_engagement_by_dedup(&db, "once").unwrap().unwrap();
        assert_eq!(latest.state, ValueState::Engaged);
        assert_eq!(latest.engagement.as_deref(), Some(ENGAGEMENT_USED));
        let second = ValueItem::new("t", ValueKind::ActionNeeded, "a", "b").with_dedup_key("once");
        emit(&db, &second).unwrap();
        assert_eq!(
            latest_state_by_dedup(&db, "once").unwrap(),
            Some(ValueState::Pending),
            "a spent approval does not swallow the next request"
        );
    }

    #[test]
    fn waiting_items_are_counted_by_prefix_until_answered_or_expired() {
        let db = open_db();
        for key in ["connector:g1:a", "connector:g1:b", "connector:g2:a"] {
            let item = ValueItem::new("t", ValueKind::ActionNeeded, "a", "b").with_dedup_key(key);
            emit(&db, &item).unwrap();
        }
        let mut stale =
            ValueItem::new("t", ValueKind::ActionNeeded, "a", "b").with_dedup_key("connector:g1:c");
        stale.expires_at = Some(Utc::now() - chrono::Duration::hours(1));
        emit(&db, &stale).unwrap();
        assert_eq!(count_waiting_with_prefix(&db, "connector:g1:").unwrap(), 2);
        assert_eq!(
            count_waiting_with_prefix(&db, "connector:g_:").unwrap(),
            0,
            "no LIKE wildcards"
        );
        let first = find_active_by_dedup(&db, ValueKind::ActionNeeded, "connector:g1:a")
            .unwrap()
            .unwrap();
        assert!(dismiss_by_id(&db, &first.id).unwrap());
        assert_eq!(count_waiting_with_prefix(&db, "connector:g1:").unwrap(), 1);
    }

    #[test]
    fn approve_by_id_engages_active_items_once_and_rejects_short_prefixes() {
        let db = open_db();
        let item = ValueItem::new("t", ValueKind::ActionNeeded, "a", "b").with_dedup_key("ap");
        let id = item.id.clone();
        emit(&db, &item).unwrap();
        assert_eq!(
            latest_state_by_dedup(&db, "ap").unwrap(),
            Some(ValueState::Pending)
        );
        assert!(
            approve_by_id(&db, "ab").is_err(),
            "short prefix must not match everything"
        );
        assert!(approve_by_id(&db, &id).unwrap());
        assert_eq!(
            latest_state_by_dedup(&db, "ap").unwrap(),
            Some(ValueState::Engaged)
        );
        assert!(
            !approve_by_id(&db, &id).unwrap(),
            "an engaged item cannot be approved again"
        );
        assert_eq!(latest_state_by_dedup(&db, "never-emitted").unwrap(), None);
    }

    #[test]
    fn dismissing_an_item_stops_the_same_dedup_key_from_regenerating() {
        let db = open_db();
        let item = ValueItem::new("t", ValueKind::Fyi, "a", "b").with_dedup_key("k");
        let id = item.id.clone();
        emit(&db, &item).unwrap();
        assert!(dismiss_by_id(&db, &id).unwrap());

        // The producer re-runs and tries to emit the same content again —
        // must collapse against the dismissed row, not insert a fresh one.
        let again = ValueItem::new("t", ValueKind::Fyi, "a", "b").with_dedup_key("k");
        emit(&db, &again).unwrap();

        assert_eq!(list_by_state(&db, ValueState::Pending).unwrap().len(), 0);
        assert_eq!(
            count_by_state(&db).unwrap(),
            vec![("dismissed".to_string(), 1)]
        );
    }

    #[test]
    fn dismiss_by_id_rejects_a_wildcard_prefix() {
        let db = open_db();
        emit(&db, &ValueItem::new("t", ValueKind::Fyi, "a", "b")).unwrap();
        emit(&db, &ValueItem::new("t", ValueKind::Fyi, "c", "d")).unwrap();

        // Would otherwise LIKE-match every id and dismiss the whole queue.
        assert!(dismiss_by_id(&db, "%").is_err());
        assert_eq!(list_by_state(&db, ValueState::Pending).unwrap().len(), 2);
    }

    #[test]
    fn dismiss_all_with_a_terminal_state_filter_touches_nothing() {
        let db = open_db();
        let item = ValueItem::new("t", ValueKind::Fyi, "a", "b");
        let id = item.id.clone();
        insert(&db, &item).unwrap();
        set_delivered(&db, &id).unwrap();
        let token: String = id.chars().take(8).collect();
        record_engagement_by_token(&db, &token, "approved").unwrap();

        // Asking to "clear" already-engaged items must not flip them to
        // dismissed and wipe the engagement ledger.
        let n = dismiss_all(&db, None, Some(ValueState::Engaged)).unwrap();
        assert_eq!(n, 0);
        assert_eq!(list_by_state(&db, ValueState::Engaged).unwrap().len(), 1);
    }

    #[test]
    fn insert_and_list_pending() {
        let db = open_db();
        let item = ValueItem::new("t", ValueKind::ActionNeeded, "title", "body");
        insert(&db, &item).unwrap();
        let pending = list_by_state(&db, ValueState::Pending).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].title, "title");
    }

    #[test]
    fn emit_collapses_duplicate_dedup_key() {
        let db = open_db();
        let a = ValueItem::new("t", ValueKind::Fyi, "a", "b").with_dedup_key("k");
        let b = ValueItem::new("t", ValueKind::Fyi, "c", "d").with_dedup_key("k");
        emit(&db, &a).unwrap();
        emit(&db, &b).unwrap();
        assert_eq!(list_by_state(&db, ValueState::Pending).unwrap().len(), 1);
    }

    #[test]
    fn list_pending_sorted_by_score_desc() {
        let db = open_db();
        emit(&db, &ValueItem::new("t", ValueKind::Fyi, "low", "b")).unwrap();
        emit(
            &db,
            &ValueItem::new("t", ValueKind::ActionNeeded, "high", "b"),
        )
        .unwrap();
        let pending = list_by_state(&db, ValueState::Pending).unwrap();
        assert_eq!(pending[0].title, "high");
    }

    #[test]
    fn deliver_then_engage_by_token() {
        let db = open_db();
        let item = ValueItem::new("t", ValueKind::Proposal, "p", "b");
        let id = item.id.clone();
        insert(&db, &item).unwrap();
        set_delivered(&db, &id).unwrap();
        let token: String = id.chars().take(8).collect();
        assert!(record_engagement_by_token(&db, &token, "approved").unwrap());
        let engaged = list_by_state(&db, ValueState::Engaged).unwrap();
        assert_eq!(engaged.len(), 1);
        assert_eq!(engaged[0].id, id);
    }

    #[test]
    fn engage_only_matches_delivered_items() {
        let db = open_db();
        let item = ValueItem::new("t", ValueKind::Fyi, "p", "b");
        let token: String = item.id.chars().take(8).collect();
        insert(&db, &item).unwrap(); // still pending, not delivered
        assert!(!record_engagement_by_token(&db, &token, "approved").unwrap());
    }

    /// A short ref that names two waiting items answers neither: an approval approves exactly
    /// one request, so the person has to say which.
    #[test]
    fn an_ambiguous_prefix_approves_nothing() {
        let db = open_db();
        for (id, dedup) in [("cafe0001-a", "ask:a"), ("cafe0002-b", "ask:b")] {
            let mut item =
                ValueItem::new("t", ValueKind::ActionNeeded, "a", "b").with_dedup_key(dedup);
            item.id = id.into();
            insert(&db, &item).unwrap();
            set_delivered(&db, id).unwrap();
        }
        assert!(record_engagement_by_token(&db, "cafe", "approved").is_err());
        assert!(approve_by_id(&db, "cafe").is_err());
        assert_eq!(list_by_state(&db, ValueState::Engaged).unwrap().len(), 0);
        assert!(!is_signed_approval(&db, "ask:a").unwrap());
        assert!(!is_signed_approval(&db, "ask:b").unwrap());

        assert!(record_engagement_by_token(&db, "cafe0001", "approved").unwrap());
        assert!(is_signed_approval(&db, "ask:a").unwrap());
        assert!(!is_signed_approval(&db, "ask:b").unwrap());
        assert!(
            approve_by_id(&db, "cafe").unwrap(),
            "the one item still waiting is no longer ambiguous"
        );
        assert!(is_signed_approval(&db, "ask:b").unwrap());
    }

    #[test]
    fn answer_by_id_matches_the_whole_id_and_never_reopens_a_settled_item() {
        let db = open_db();
        let mut item =
            ValueItem::new("t", ValueKind::ActionNeeded, "a", "b").with_dedup_key("ask:x");
        item.id = "beef0001-x".into();
        insert(&db, &item).unwrap();

        assert_eq!(
            answer_by_id(&db, "beef", "approved").unwrap(),
            Answered::NotFound
        );
        assert_eq!(
            answer_by_id(&db, "beef0001-x", "approved").unwrap(),
            Answered::Recorded,
            "a pending item is answered, not only a delivered one"
        );
        assert!(is_signed_approval(&db, "ask:x").unwrap());
        assert_eq!(
            answer_by_id(&db, "beef0001-x", "approved").unwrap(),
            Answered::AlreadySo
        );
        assert!(consume_approval(&db, "ask:x").unwrap());
        assert_eq!(
            answer_by_id(&db, "beef0001-x", "approved").unwrap(),
            Answered::Settled(ValueState::Engaged)
        );
        assert!(
            !consume_approval(&db, "ask:x").unwrap(),
            "a spent approval is not re-armed"
        );
        assert_eq!(
            answer_by_id(&db, "beef0001-x", "dismissed").unwrap(),
            Answered::Settled(ValueState::Engaged)
        );
        assert!(answer_by_id(&db, "beef0001-x", "bogus").is_err());
    }

    #[test]
    fn record_engagement_by_token_rejects_a_wildcard_token() {
        // Regression: an unauthenticated web API route passes a URL path
        // segment straight into this function. `%` would otherwise match
        // and mass-engage every delivered row in one request.
        let db = open_db();
        let item = ValueItem::new("t", ValueKind::Fyi, "p", "b");
        let id = item.id.clone();
        insert(&db, &item).unwrap();
        set_delivered(&db, &id).unwrap();

        assert!(!record_engagement_by_token(&db, "%", "approved").unwrap());
        assert!(!record_engagement_by_token(&db, "_", "approved").unwrap());

        // The real token still works after the wildcard attempts.
        let token: String = id.chars().take(8).collect();
        assert!(record_engagement_by_token(&db, &token, "approved").unwrap());
    }

    #[test]
    fn gc_expires_only_old_pending() {
        let db = open_db();
        let mut old = ValueItem::new("t", ValueKind::Fyi, "old", "b");
        old.expires_at = Some(Utc::now() - chrono::Duration::days(1));
        insert(&db, &old).unwrap();
        let fresh = ValueItem::new("t", ValueKind::Fyi, "fresh", "b");
        insert(&db, &fresh).unwrap();
        assert_eq!(gc_expired(&db).unwrap(), 1);
        assert_eq!(list_by_state(&db, ValueState::Pending).unwrap().len(), 1);
        assert_eq!(list_by_state(&db, ValueState::Expired).unwrap().len(), 1);
    }

    #[test]
    fn link_round_trips_and_new_items_wait_for_one_push_claim() {
        let db = open_db();
        let since = Utc::now() - chrono::Duration::minutes(1);
        let item =
            ValueItem::new("agent_notify", ValueKind::Fyi, "Deploy done", "ok").with_link("/tasks");
        emit(&db, &item).unwrap();

        let unpushed = list_unpushed(&db, &since).unwrap();
        assert_eq!(unpushed.len(), 1);
        assert_eq!(unpushed[0].link.as_deref(), Some("/tasks"));
        assert!(claim_push(&db, &item.id).unwrap());
        assert!(!claim_push(&db, &item.id).unwrap(), "a second claim loses");
        assert!(list_unpushed(&db, &since).unwrap().is_empty());
    }

    #[test]
    fn unpushed_items_older_than_the_window_are_not_listed() {
        let db = open_db();
        let mut old = ValueItem::new("agent_notify", ValueKind::Fyi, "old", "b");
        old.created_at = Utc::now() - chrono::Duration::hours(3);
        insert(&db, &old).unwrap();
        let since = Utc::now() - chrono::Duration::hours(1);
        assert!(list_unpushed(&db, &since).unwrap().is_empty());
    }

    #[test]
    fn the_briefs_neither_spend_nor_wait_on_the_shared_nudge_budget() {
        use hq_core::types::{
            BACKUP_DIGEST_SOURCE, BRIEF_SOURCE, NUDGE_DAILY_CAP, STALE_PASS_SOURCE,
        };
        let db = open_db();
        for source in [BACKUP_DIGEST_SOURCE, STALE_PASS_SOURCE, "lane-quota"] {
            emit(&db, &ValueItem::new(source, ValueKind::Fyi, "t", "b")).unwrap();
        }
        // The budget is spent, and a brief still goes through.
        emit(
            &db,
            &ValueItem::new(BRIEF_SOURCE, ValueKind::Fyi, "Morning", "b"),
        )
        .unwrap();
        assert_eq!(
            list_by_state(&db, ValueState::Pending).unwrap().len(),
            NUDGE_DAILY_CAP + 1
        );
        // And three briefs on an otherwise quiet day leave the whole budget to everything else.
        let db = open_db();
        for (i, slot) in ["morning", "midday", "evening"].into_iter().enumerate() {
            let item = ValueItem::new(BRIEF_SOURCE, ValueKind::Fyi, slot, "b")
                .with_dedup_key(format!("brief-day-{i}"));
            emit(&db, &item).unwrap();
        }
        for source in [BACKUP_DIGEST_SOURCE, STALE_PASS_SOURCE, "lane-quota"] {
            emit(&db, &ValueItem::new(source, ValueKind::Fyi, "t", "b")).unwrap();
        }
        assert_eq!(list_by_state(&db, ValueState::Pending).unwrap().len(), 6);
    }

    #[test]
    fn housekeeping_nudges_share_one_daily_budget() {
        use hq_core::types::{BACKUP_DIGEST_SOURCE, NUDGE_DAILY_CAP, STALE_PASS_SOURCE};
        let db = open_db();
        let sources = [
            BACKUP_DIGEST_SOURCE,
            STALE_PASS_SOURCE,
            "finance_nudge",
            "vault_health",
        ];
        for source in sources {
            emit(&db, &ValueItem::new(source, ValueKind::Fyi, "t", "b")).unwrap();
        }
        let raised: Vec<_> = list_by_state(&db, ValueState::Pending).unwrap();
        assert_eq!(raised.len(), NUDGE_DAILY_CAP, "the fourth nudge is dropped");

        // What the owner has to answer, a reminder they set, and any other source still go through.
        emit(
            &db,
            &ValueItem::new("vault_health", ValueKind::Proposal, "fix links", "b"),
        )
        .unwrap();
        emit(
            &db,
            &ValueItem::new("reminder", ValueKind::Fyi, "call", "b"),
        )
        .unwrap();
        emit(
            &db,
            &ValueItem::new("agent_notify", ValueKind::Fyi, "done", "b"),
        )
        .unwrap();
        assert_eq!(
            list_by_state(&db, ValueState::Pending).unwrap().len(),
            NUDGE_DAILY_CAP + 3
        );
    }

    #[test]
    fn nudges_older_than_a_day_do_not_use_up_the_budget() {
        use hq_core::types::NUDGE_DAILY_CAP;
        let db = open_db();
        for i in 0..NUDGE_DAILY_CAP {
            let mut old = ValueItem::new("backup_digest", ValueKind::Fyi, format!("old {i}"), "b");
            old.created_at = Utc::now() - chrono::Duration::hours(30);
            insert(&db, &old).unwrap();
        }
        emit(
            &db,
            &ValueItem::new("backup_digest", ValueKind::Fyi, "new", "b"),
        )
        .unwrap();
        assert_eq!(
            list_by_state(&db, ValueState::Pending).unwrap().len(),
            NUDGE_DAILY_CAP + 1
        );
    }

    #[test]
    fn tips_cannot_take_the_slots_something_broken_needs() {
        use hq_core::types::{
            ADOPTION_DIGEST_SOURCE, COLLECTION_TIP_SOURCE, HOST_BEHIND_SOURCE, LANE_QUOTA_SOURCE,
            TIP_DAILY_CAP, VAULT_HEALTH_SOURCE,
        };
        let db = open_db();
        // Three tips arrive first, as they would on a Monday: only the tips' share gets through.
        for source in [
            ADOPTION_DIGEST_SOURCE,
            COLLECTION_TIP_SOURCE,
            VAULT_HEALTH_SOURCE,
        ] {
            emit(&db, &ValueItem::new(source, ValueKind::Fyi, "t", "b")).unwrap();
        }
        assert_eq!(
            list_by_state(&db, ValueState::Pending).unwrap().len(),
            TIP_DAILY_CAP
        );
        // So a lagging computer and a lane's allowance still have room.
        for source in [HOST_BEHIND_SOURCE, LANE_QUOTA_SOURCE] {
            emit(&db, &ValueItem::new(source, ValueKind::Fyi, "t", "b")).unwrap();
        }
        assert_eq!(
            list_by_state(&db, ValueState::Pending).unwrap().len(),
            TIP_DAILY_CAP + 2
        );
        // What was held back is counted, once per rule and source, not once per retry.
        for _ in 0..4 {
            emit(
                &db,
                &ValueItem::new(COLLECTION_TIP_SOURCE, ValueKind::Fyi, "t", "b"),
            )
            .unwrap();
        }
        let by_rule = db
            .with_conn(|c| crate::nudge_ledger::withheld_by_rule(c, Utc::now().timestamp()))
            .unwrap();
        assert_eq!(by_rule.get("tip_cap"), Some(&2), "{by_rule:?}");
    }

    #[test]
    fn a_source_left_unread_three_times_stops_and_is_counted() {
        use hq_core::types::ADOPTION_DIGEST_SOURCE;
        let db = open_db();
        for days in [21, 14, 7] {
            let mut old = ValueItem::new(ADOPTION_DIGEST_SOURCE, ValueKind::Fyi, "old", "b");
            old.created_at = Utc::now() - chrono::Duration::days(days);
            insert(&db, &old).unwrap();
        }
        emit(
            &db,
            &ValueItem::new(ADOPTION_DIGEST_SOURCE, ValueKind::Fyi, "new", "b"),
        )
        .unwrap();
        assert_eq!(list_by_state(&db, ValueState::Pending).unwrap().len(), 3);
        let by_rule = db
            .with_conn(|c| crate::nudge_ledger::withheld_by_rule(c, Utc::now().timestamp()))
            .unwrap();
        assert_eq!(by_rule.get("ignored"), Some(&1), "{by_rule:?}");
    }

    #[test]
    fn counts_items_from_the_named_sources_in_the_window() {
        let db = open_db();
        let since = Utc::now() - chrono::Duration::hours(1);
        for source in ["agent_notify", "agent_notify_relay", "email-triage"] {
            emit(&db, &ValueItem::new(source, ValueKind::Fyi, "t", "b")).unwrap();
        }
        let n =
            count_from_sources_since(&db, &["agent_notify", "agent_notify_relay"], &since).unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn owner_answers_and_expiry_record_approval_decisions() {
        use crate::approval_decisions::{FolderClass, Verdict, recent};
        let db = open_db();
        let make_req = |id_tag: &str, tool: &str, args: serde_json::Value, expired: bool| {
            let mut item = ValueItem::new("owner-approval", ValueKind::ActionNeeded, "t", "b")
                .with_dedup_key(format!("owner-approval:web:t1:{tool}:{id_tag}"));
            item.created_at = Utc::now() - chrono::Duration::seconds(90);
            if expired {
                item.expires_at = Some(Utc::now() - chrono::Duration::seconds(10));
            }
            let call = crate::approval_requests::HeldCall {
                tool,
                args: &args,
                why: crate::owner_approvals::Why::Policy,
                tainted: true,
                taint_source: Some("web_fetch"),
            };
            crate::approval_requests::file_call(&db, &item, &call).unwrap();
            item
        };

        let a = make_req(
            "a",
            "host_run",
            serde_json::json!({"cwd": "/Users/alice/Developer/app", "argv": ["git", "push", "origin", "secret"]}),
            false,
        );
        assert_eq!(
            answer_by_id(&db, &a.id, "approved").unwrap(),
            Answered::Recorded
        );

        let b = make_req(
            "b",
            "bash",
            serde_json::json!({"command": "rm -rf /tmp/secret"}),
            false,
        );
        assert_eq!(
            answer_by_id(&db, &b.id, "dismissed").unwrap(),
            Answered::Recorded
        );

        let c = make_req(
            "c",
            "host_run",
            serde_json::json!({"cwd": "/Users/alice/Downloads/x", "argv": ["cargo", "test", "secret_test"]}),
            false,
        );
        assert!(approve_by_id(&db, &c.id).unwrap());

        let d = make_req(
            "d",
            "bash",
            serde_json::json!({"command": "curl https://secret.example.com/tok"}),
            false,
        );
        assert!(dismiss_by_id(&db, &d.id).unwrap());

        let e = make_req(
            "e",
            "bash",
            serde_json::json!({"command": "gh pr create --title secret"}),
            true,
        );
        assert_eq!(gc_expired(&db).unwrap(), 1);

        let rows = recent(&db, 7, 20).unwrap();
        assert_eq!(rows.len(), 5);
        let find = |id: &str| rows.iter().find(|r| r.item_id == id).unwrap();

        let ra = find(&a.id);
        assert_eq!(ra.verdict, Verdict::Approved);
        assert_eq!(ra.shape, "git push");
        assert_eq!(ra.folder_class, FolderClass::WorkFolder);
        assert_eq!(ra.taint_source.as_deref(), Some("web_fetch"));
        assert!(ra.seconds_waited >= 80);

        assert_eq!(find(&b.id).verdict, Verdict::Declined);
        assert_eq!(find(&b.id).shape, "rm");
        assert_eq!(find(&c.id).verdict, Verdict::Approved);
        assert_eq!(find(&c.id).shape, "cargo test");
        assert_eq!(find(&c.id).folder_class, FolderClass::HomeOther);
        assert_eq!(find(&d.id).verdict, Verdict::Declined);
        assert_eq!(find(&d.id).shape, "curl");
        assert_eq!(find(&e.id).verdict, Verdict::Expired);
        assert_eq!(find(&e.id).shape, "gh pr create");
        assert!(find(&e.id).seconds_waited >= 70);
    }
}
