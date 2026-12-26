//! "Every computer answers and runs a current build."
//!
//! Checked every ten minutes from what each computer itself answered to that look
//! (`host_builds::refresh`), never from what an update said about itself.
//!
//! - **Current** means no more than a day behind the newest build any of the owner's computers runs.
//!   A computer a day behind is updated by `host_update::keep` (never forced: it waits while anything
//!   works there). One that is still behind after three days is raised in Needs you.
//! - **Answers** means it answered within the last day, so a laptop asleep overnight says nothing.
//!   Nothing can be repaired on a computer that does not answer, so after a day the owner hears,
//!   once.
//!
//! The computer HQ runs on is updated by its own app, so it is only watched.

use std::collections::HashSet;

use anyhow::Result;
use hq_core::types::{HOST_BEHIND_SOURCE, HOST_SILENT_SOURCE, ValueItem, ValueKind};
use hq_db::Database;
use hq_db::host_builds::HostBuild;
use hq_db::kept;
use serde_json::{Value, json};

use crate::host_builds::{Build, Reading, behind, main_build, short};
use crate::host_update::{keep, keeps_others_current};

const RESULT: &str = "computers_current";
const STATEMENT: &str = "Every computer answers and runs a current build";
const ANSWERS: &str = "answers";
const CURRENT: &str = "current";
/// The subject for the computer HQ itself runs on.
const THIS_DEVICE: &str = "this-device";

/// A computer silent for this long no longer counts as asleep.
pub const SILENT_SECS: i64 = 24 * 60 * 60;
/// HQ releases several times a day; a computer behind for this long is due an update.
pub const BEHIND_SECS: i64 = 24 * 60 * 60;
/// Behind for this long although HQ keeps it current: the owner hears.
pub const STUCK_SECS: i64 = 3 * 24 * 60 * 60;
/// A check older than this says nothing about now.
const FRESH_SECS: i64 = 60 * 60;

/// What the check asks of the repair and the inbox.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// Computers to update now.
    pub update: HashSet<String>,
    /// Computers HQ has not managed to update for days.
    pub stuck: HashSet<String>,
}

fn key(host: &str) -> String {
    format!("host-silent:{host}")
}

fn version_of(reading: &Reading) -> Option<(&str, &str)> {
    match reading {
        Reading::Build(b) => Some((&b.version, &b.git_sha)),
        Reading::VersionOnly(v) => Some((v, "")),
        Reading::Silent => None,
    }
}

/// The newest build number among HQ's own and what the computers answered just now.
fn newest(readings: &[(String, Reading)], own: &Build) -> Option<u64> {
    readings
        .iter()
        .filter_map(|(_, r)| version_of(r))
        .map(|(v, _)| v)
        .chain([own.version.as_str()])
        .filter_map(main_build)
        .max()
}

/// Records which part of the result does not hold for each computer, and since when.
fn check(
    db: &Database,
    readings: &[(String, Reading)],
    own: &Build,
    now: i64,
) -> Result<(Found, HashSet<String>)> {
    let rows = hq_db::host_builds::list(db)?;
    let row_of = |host: &str| rows.iter().find(|r: &&HostBuild| r.host == host);
    let newest = newest(readings, own);
    let older = |version: &str| main_build(version).zip(newest).is_some_and(|(v, n)| v < n);
    let mut found = Found::default();
    let mut answered = HashSet::new();
    let mut seen = HashSet::from([THIS_DEVICE.to_string()]);
    for (host, reading) in readings {
        if hq_core::config::is_own_host(host) {
            continue;
        }
        seen.insert(host.clone());
        let row = row_of(host);
        let Some((version, git_sha)) = version_of(reading) else {
            let began = row.and_then(|r| r.answered_at);
            kept::note_off(db, RESULT, host, ANSWERS, "silent", began, now)?;
            continue;
        };
        answered.insert(host.clone());
        kept::note_holds(db, RESULT, host, ANSWERS)?;
        // A build the computer's own channel calls the newest for it is as current as it can be.
        let behind = !keep::has_newest_offered(host, version, now)
            && (older(version) || row.is_some_and(|r| behind::is_stale(r, own, now)));
        if !behind {
            kept::note_holds(db, RESULT, host, CURRENT)?;
            continue;
        }
        let mark = short(version, git_sha);
        let off = now - kept::note_off(db, RESULT, host, CURRENT, &mark, None, now)?;
        if off >= BEHIND_SECS {
            found.update.insert(host.clone());
        }
        if off >= STUCK_SECS {
            found.stuck.insert(host.clone());
        }
    }
    if older(&own.version) {
        let mark = short(&own.version, &own.git_sha);
        kept::note_off(db, RESULT, THIS_DEVICE, CURRENT, &mark, None, now)?;
    } else {
        kept::note_holds(db, RESULT, THIS_DEVICE, CURRENT)?;
    }
    // A computer that was removed takes its rows and its items with it.
    let mut gone = HashSet::new();
    for off in kept::list(db, RESULT)? {
        if !seen.contains(&off.subject) {
            kept::note_holds(db, RESULT, &off.subject, &off.aspect)?;
            gone.insert(off.subject);
        }
    }
    hq_db::host_behind::settle(db, &gone, chrono::Utc::now())?;
    answered.extend(gone);
    kept::note_checked(db, RESULT, now)?;
    Ok((found, answered))
}

fn silent_item(host: &str) -> ValueItem {
    let name: String = host.chars().filter(|c| !c.is_control()).take(60).collect();
    let mut item = ValueItem::new(
        HOST_SILENT_SOURCE,
        ValueKind::Fyi,
        format!("{name} has not answered for a day"),
        format!(
            "HQ cannot keep {name} up to date or send work there until it answers. Wake it, or \
             check that it is on and online. If you no longer use it, take it off under Paired \
             devices in HQ's settings, or ask HQ to remove it."
        ),
    );
    item.dedup_key = Some(key(host));
    item
}

fn this_device_item(own: &Build) -> ValueItem {
    let ours = short(&own.version, &own.git_sha);
    let mut item = ValueItem::new(
        HOST_BEHIND_SOURCE,
        ValueKind::Fyi,
        "HQ on this device is out of date",
        format!(
            "It has run {ours} for three days while another of your computers runs a newer build. \
             On a phone, open Settings, then Updates."
        ),
    );
    item.dedup_key = Some(hq_db::host_behind::key(THIS_DEVICE));
    item
}

/// Raises what only the owner can fix, once each, and takes back what has come right. A computer
/// behind is raised by `host_builds::behind`, told which ones are stuck.
fn tell(db: &Database, own: &Build, answered: &HashSet<String>, now: i64) -> Result<()> {
    hq_db::kept_silent::settle(db, &key, answered, chrono::Utc::now())?;
    let off = kept::list(db, RESULT)?;
    let waiting: HashSet<String> = hq_db::host_outages::list(db)?
        .into_iter()
        .filter(|o| o.alert_item_id.is_some())
        .map(|o| o.host)
        .collect();
    for o in &off {
        let for_secs = now - o.since;
        // A computer with helpers waiting on it has its own alert already.
        if o.aspect == ANSWERS && for_secs >= SILENT_SECS && !waiting.contains(&o.subject) {
            hq_db::value_items::emit(db, &silent_item(&o.subject))?;
        }
    }
    let mine = off.iter().find(|o| o.subject == THIS_DEVICE);
    match mine {
        Some(o) if now - o.since >= STUCK_SECS => {
            hq_db::value_items::emit(db, &this_device_item(own))?;
        }
        Some(_) => {}
        None => {
            let settled = HashSet::from([THIS_DEVICE.to_string()]);
            hq_db::host_behind::settle(db, &settled, chrono::Utc::now())?;
        }
    }
    Ok(())
}

/// One pass over what the computers just answered.
pub fn pass(db: &Database, readings: &[(String, Reading)], own: &Build, now: i64) -> Result<Found> {
    let (found, answered) = check(db, readings, own, now)?;
    tell(db, own, &answered, now)?;
    Ok(found)
}

/// What HQ is doing about a computer that is behind.
fn doing(host: &str) -> String {
    if host == THIS_DEVICE {
        return "its own app updates it; on a phone, Settings, then Updates".into();
    }
    if !keeps_others_current() {
        return "updating by itself is switched off: host_update check, then apply".into();
    }
    if !keep::sees_to(host) {
        return "it cannot update itself: host_update check says why".into();
    }
    match keep::last_said(host) {
        Some(why) => format!("HQ tries again; last time: {why}"),
        None => "HQ updates it once it is a day behind and nothing is working there".into(),
    }
}

/// The result as it stands, for `host_overview`: `None` before the first check.
pub fn view(db: &Database, now: i64) -> Option<Value> {
    let checked = kept::checked_at(db, RESULT).ok()??;
    let mut off = Vec::new();
    let mut catching_up = Vec::new();
    for o in kept::list(db, RESULT).ok()? {
        let secs = (now - o.since).max(0);
        let silent = o.aspect == ANSWERS;
        let name = if o.subject == THIS_DEVICE {
            "this device"
        } else {
            &o.subject
        };
        let row = json!({
            "computer": name,
            "problem": if silent { "does not answer".into() } else { format!("still on {}", o.mark) },
            "for_hours": secs / 3600,
            "next": if silent {
                "wake it, or remove it if it is gone for good".into()
            } else {
                doing(&o.subject)
            },
        });
        if secs >= if silent { SILENT_SECS } else { BEHIND_SECS } {
            off.push(row);
        } else {
            catching_up.push(row);
        }
    }
    let fresh = now - checked <= FRESH_SECS;
    Some(json!({
        "result": STATEMENT,
        "holds": fresh.then_some(off.is_empty()),
        "checked_minutes_ago": (now - checked).max(0) / 60,
        "not_holding": off,
        "within_its_day": catching_up,
    }))
}

#[cfg(test)]
mod tests;
