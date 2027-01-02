//! Who is starting what, so independent starts run side by side and the ones that would collide
//! wait for each other. One row per start (`hq_db::start_claims`), so it
//! holds across every process that shares the database. No row is held inside a transaction while
//! a computer is asked anything.
//!
//! Three kinds:
//! - **task**: one start at a time for one task (a handoff and its retries).
//! - **writer**: one start at a time for the same files of one shared folder, until the first has
//!   recorded where it writes (`checkout::check_writers` then sees it).
//! - **origin**: a place under a cap on sessions of one origin, until the session has its row.
//!
//! A holder renews its row while it works. A row that stops being renewed was left by a process
//! that died. For a task that matters: its helper may have started on a computer without ever
//! being recorded, so whoever takes the row over is told which session and computer to look for.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use hq_db::Database;
use hq_db::start_claims::{self as rows, Claim as Row, in_tx};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::checkout::overlap;

const TASK: &str = "start:task:";
const WRITER: &str = "start:writer:";
const ORIGIN: &str = "start:origin:";
/// Between the parts of a path: a character no host name, folder or id holds.
const SEP: char = '\u{1f}';

/// How long a row lives past its last renewal.
#[cfg(not(test))]
const LEASE: Duration = Duration::from_secs(60);
#[cfg(test)]
const LEASE: Duration = Duration::from_secs(2);
/// How often a holder renews. Also how long an expired row is watched before it is believed
/// dead: a holder whose computer just woke from sleep gets to renew first.
#[cfg(not(test))]
const BEAT: Duration = Duration::from_secs(10);
#[cfg(test)]
const BEAT: Duration = Duration::from_millis(200);
const POLL: Duration = Duration::from_millis(200);
/// Added to a computer's own launch bound when waiting for someone else's start there.
pub(super) const WAIT_MARGIN: Duration = Duration::from_secs(30);

/// The start a row stands for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Holder {
    /// The id the session will have. Unique, so it also tells holders apart.
    pub(super) session: String,
    pub(super) host: String,
    /// Paths a writer owns in the folder; empty is all of it.
    #[serde(default)]
    pub(super) owns: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OnDrop {
    Remove,
    /// The outcome is unknown: keep the row, already expired, for the next start to look into.
    Keep,
}

/// A held row. Dropped, it is removed, unless [`Claim::launching`] said a computer may now be
/// starting a helper, when it is kept for the next start to look into.
#[must_use = "dropping the claim gives it up"]
pub(super) struct Claim {
    db: Arc<Database>,
    path: String,
    holder: String,
    on_drop: OnDrop,
    beat: Option<tokio::task::JoinHandle<()>>,
}

impl Claim {
    fn held(db: &Arc<Database>, path: String, holder: String) -> Self {
        let beat = Self::renewing(db, &path, &holder);
        Self {
            db: db.clone(),
            path,
            holder,
            on_drop: OnDrop::Remove,
            beat: Some(beat),
        }
    }

    fn renewing(db: &Arc<Database>, path: &str, holder: &str) -> tokio::task::JoinHandle<()> {
        let (d, p, h) = (db.clone(), path.to_string(), holder.to_string());
        tokio::spawn(async move {
            let mut every = tokio::time::interval(BEAT);
            loop {
                every.tick().await;
                let until = now() + millis(LEASE);
                if let Err(e) = d.with_conn(|c| rows::set_expiry(c, &p, &h, until)) {
                    tracing::warn!(error = %e, "a helper start's claim was not renewed");
                }
            }
        })
    }

    /// The cut-off start this claim took over has been looked into: the row names `me` now.
    pub(super) fn now_names(&mut self, me: &Holder) -> Result<()> {
        self.stop_renewing();
        let mine = encode(me);
        self.db.with_conn(|c| write(c, &self.path, &mine))?;
        self.beat = Some(Self::renewing(&self.db, &self.path, &mine));
        self.holder = mine;
        self.on_drop = OnDrop::Remove;
        Ok(())
    }

    /// From here a computer may be starting the helper: a claim dropped now is kept.
    pub(super) fn launching(&mut self) {
        self.on_drop = OnDrop::Keep;
    }

    /// Nothing is left to look into: the helper is recorded, or nothing runs.
    pub(super) fn settle(mut self) {
        self.on_drop = OnDrop::Remove;
    }

    /// Nobody can say whether the helper runs. The row stays for the next start.
    pub(super) fn leave_unsettled(mut self) {
        self.on_drop = OnDrop::Keep;
    }

    fn stop_renewing(&mut self) {
        if let Some(beat) = self.beat.take() {
            beat.abort();
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.stop_renewing();
        let done = self.db.with_conn(|c| match self.on_drop {
            OnDrop::Remove => rows::remove(c, &self.path, &self.holder),
            OnDrop::Keep => rows::set_expiry(c, &self.path, &self.holder, 0).map(|_| ()),
        });
        if let Err(e) = done {
            tracing::warn!(error = %e, "a helper start's claim was not closed");
        }
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn millis(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

fn encode(holder: &Holder) -> String {
    serde_json::to_string(holder).unwrap_or_default()
}

fn decode(holder: &str) -> Holder {
    serde_json::from_str(holder).unwrap_or_default()
}

fn write(c: &Connection, path: &str, holder: &str) -> Result<()> {
    rows::put(c, path, holder, now() + millis(LEASE))
}

/// What one look at a task's row found.
enum Look {
    Taken,
    /// A cut-off start's row, now held and still naming it.
    TookOver(String),
    /// Expired, but not yet watched for a beat.
    Stale(Row),
    Busy,
}

/// The one start allowed for `task` at a time, waiting up to `wait` for another to finish. The
/// second value is a start of this task that was cut off, if there was one: its helper may be
/// running on that computer with no record. The row goes on naming it, so that it is not
/// forgotten if this process dies, until [`Claim::now_names`] says it has been looked into.
pub(super) async fn task(
    db: &Arc<Database>,
    task: &str,
    me: &Holder,
    wait: Duration,
) -> Result<(Claim, Option<Holder>)> {
    let path = format!("{TASK}{task}");
    let mine = encode(me);
    let began = Instant::now();
    let mut watched: Option<Row> = None;
    loop {
        let look = db.with_conn(|c| {
            in_tx(c, |c| {
                Ok(match rows::get(c, &path)? {
                    None => {
                        write(c, &path, &mine)?;
                        Look::Taken
                    }
                    // Left unsettled, or watched for a beat and still not renewed.
                    Some(row) if row.expires_at == 0 || watched.as_ref() == Some(&row) => {
                        write(c, &path, &row.holder)?;
                        Look::TookOver(row.holder)
                    }
                    Some(row) if row.expires_at <= now() => Look::Stale(row),
                    Some(_) => Look::Busy,
                })
            })
        })?;
        match look {
            Look::Taken => return Ok((Claim::held(db, path, mine), None)),
            Look::TookOver(holder) => {
                let cut_off = decode(&holder);
                let mut claim = Claim::held(db, path, holder);
                claim.on_drop = OnDrop::Keep;
                return Ok((claim, Some(cut_off)));
            }
            Look::Stale(row) => {
                watched = Some(row);
                tokio::time::sleep(BEAT + POLL).await;
            }
            Look::Busy => {
                if began.elapsed() >= wait {
                    bail!(
                        "a helper is already being started for this task and has not finished starting. Nothing more was started; make the same call again shortly."
                    );
                }
                tokio::time::sleep(POLL).await;
            }
        }
    }
}

/// Waits until no other start is writing to the same paths of `folder`, then claims them.
/// `parent` is not waited for: a session that delegates in its own folder waits on its worker.
pub(super) async fn writer(
    db: &Arc<Database>,
    folder: &str,
    parent: Option<&str>,
    me: &Holder,
    wait: Duration,
) -> Result<Claim> {
    let prefix = format!("{WRITER}{}{SEP}{folder}{SEP}", me.host);
    let path = format!("{prefix}{}", me.session);
    let mine = encode(me);
    let began = Instant::now();
    loop {
        let taken = db.with_conn(|c| {
            in_tx(c, |c| {
                for row in rows::under(c, &prefix)? {
                    // A dead writer left nothing to look into: if it started, it has its own row.
                    if row.expires_at <= now() {
                        rows::remove(c, &row.path, &row.holder)?;
                        continue;
                    }
                    let other = decode(&row.holder);
                    if parent != Some(other.session.as_str()) && overlap(&other.owns, &me.owns) {
                        return Ok(false);
                    }
                }
                write(c, &path, &mine)?;
                Ok(true)
            })
        })?;
        if taken {
            return Ok(Claim::held(db, path, mine));
        }
        if began.elapsed() >= wait {
            bail!(
                "another helper is still being started in {folder}. Nothing was started; make the same call again shortly, or give this one its own worktree."
            );
        }
        tokio::time::sleep(POLL).await;
    }
}

/// How many starts of these origins hold a place but have no session row yet.
pub(super) fn starting(c: &Connection, origins: &[&str]) -> Result<i64> {
    let mut n = 0;
    for origin in origins {
        for row in rows::under(c, &format!("{ORIGIN}{origin}{SEP}"))? {
            if row.expires_at > now()
                && hq_db::harness_sessions_registry::get(c, &decode(&row.holder).session)?.is_none()
            {
                n += 1;
            }
        }
    }
    Ok(n)
}

/// A place for a start of `origin`, taken in the same transaction as `check` saw there was room.
pub(super) fn origin(
    db: &Arc<Database>,
    origin: &str,
    me: &Holder,
    check: impl FnOnce(&Connection) -> Result<()>,
) -> Result<Claim> {
    let path = format!("{ORIGIN}{origin}{SEP}{}", me.session);
    let mine = encode(me);
    db.with_conn(|c| {
        in_tx(c, |c| {
            check(c)?;
            write(c, &path, &mine)
        })
    })?;
    Ok(Claim::held(db, path, mine))
}

#[cfg(test)]
#[path = "start_claim_tests.rs"]
mod tests;
