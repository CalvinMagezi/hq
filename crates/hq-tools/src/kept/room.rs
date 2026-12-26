//! "No disk is about to fill."
//!
//! A computer already under its free space is said elsewhere (`machines::disk`, the disk
//! watchdog). This looks ahead: from the least free space seen each day it works out when a disk
//! will get there, and says so once while there are still days to act. The rate is the middle of
//! all day-to-day rates, so one large download or one cleanup does not decide it. Nothing is
//! cleaned or bought; the notice proposes.

use std::path::Path;

use anyhow::Result;
use hq_core::machine_facts::{DEFAULT_MIN_FREE_GIB, MachineFacts};
use hq_core::types::{SELF_WATCH_SOURCE, ValueItem, ValueKind};
use hq_db::Database;
use hq_db::kept;
use hq_db::machines::Machine;
use hq_db::self_watch;
use serde_json::{Value, json};

const RESULT: &str = "room_to_grow";
const STATEMENT: &str = "No disk is about to fill";
const ASPECT: &str = "disk";
const ITEM_PREFIX: &str = "room:";
/// The disk of the device HQ runs on.
const THIS_DEVICE: &str = "this-device";

const DAY: i64 = 24 * 60 * 60;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
/// Readings older than this say nothing about the present rate.
const WINDOW: i64 = 14 * DAY;
const MIN_DAYS: usize = 4;
/// Slower filling than this is noise.
const MIN_GIB_A_DAY: f64 = 0.25;
/// Tell this far ahead.
const WARN_DAYS: i64 = 14;
/// Take it back only once it is clearly further off, so it does not come and go.
const CLEAR_DAYS: i64 = 21;
/// Disks smaller than this are not where work lands (a boot partition, a small stick).
const SMALL_DISK: u64 = 16 * 1024 * 1024 * 1024;
/// Facts older than this are not a reading of today.
const FRESH_FACTS: i64 = 2 * 60 * 60;

/// One disk as read now.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub subject: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
}

/// The space HQ keeps free: the usual target, or a tenth of a small disk.
fn floor_bytes(total: u64) -> f64 {
    (DEFAULT_MIN_FREE_GIB * GIB).min(total as f64 / 10.0)
}

/// The disks worth watching: this device's and each other computer's fullest large one.
pub fn readings(vault_path: &Path, machines: &[Machine], now: i64) -> Vec<Reading> {
    let mut out = Vec::new();
    if let Some(d) = hq_core::disk::disk_space(vault_path) {
        out.push(Reading {
            subject: THIS_DEVICE.to_string(),
            free_bytes: d.free_bytes,
            total_bytes: d.total_bytes,
        });
    }
    for m in machines {
        if hq_core::config::is_own_host(&m.id)
            || !m.reachable()
            || m.facts_at.is_none_or(|at| now - at > FRESH_FACTS)
        {
            continue;
        }
        let Some(facts) = m
            .facts
            .as_deref()
            .and_then(|f| serde_json::from_str::<MachineFacts>(f).ok())
        else {
            continue;
        };
        if let Some(d) = facts
            .disks
            .iter()
            .filter(|d| d.total_bytes >= SMALL_DISK)
            .min_by_key(|d| d.free_bytes)
        {
            out.push(Reading {
                subject: m.id.clone(),
                free_bytes: d.free_bytes,
                total_bytes: d.total_bytes,
            });
        }
    }
    out
}

/// Bytes gained or lost a day: the mean of the day-to-day changes without the largest loss and the
/// largest gain, so one download or one cleanup is not a trend.
fn rate(days: &[(i64, i64)]) -> Option<f64> {
    if days.len() < MIN_DAYS {
        return None;
    }
    let mut steps: Vec<f64> = days
        .windows(2)
        .filter(|w| w[1].0 > w[0].0)
        .map(|w| (w[1].1 - w[0].1) as f64 / (w[1].0 - w[0].0) as f64)
        .collect();
    if steps.len() < 3 {
        return None;
    }
    steps.sort_by(f64::total_cmp);
    let kept = &steps[1..steps.len() - 1];
    Some(kept.iter().sum::<f64>() / kept.len() as f64)
}

/// Days until the disk is down to what HQ keeps free, and the loss a day. `None` when it is not
/// filling, or is there already.
fn days_left(days: &[(i64, i64)], now_free: u64, total: u64) -> Option<(i64, f64)> {
    let per_day = -rate(days)?;
    if per_day < MIN_GIB_A_DAY * GIB {
        return None;
    }
    let room = now_free as f64 - floor_bytes(total);
    if room <= 0.0 {
        return None;
    }
    Some(((room / per_day) as i64, per_day))
}

fn gib(bytes: f64) -> String {
    format!("{:.1} GB", bytes / GIB)
}

fn name_of(subject: &str) -> String {
    if subject == THIS_DEVICE {
        "The device HQ runs on".to_string()
    } else {
        subject
            .chars()
            .filter(|c| !c.is_control())
            .take(60)
            .collect()
    }
}

fn item(subject: &str, left: i64, free: u64, per_day: f64, now: i64) -> ValueItem {
    let name = name_of(subject);
    let when = match left {
        0 => "within a day".to_string(),
        1 => "in about a day".to_string(),
        n => format!("in about {n} days"),
    };
    let body = format!(
        "{} free, and it has been losing about {} a day. Nothing was removed. Ask \"clean up the \
         disk on {}\" in chat to see what could go (it asks before removing anything), or make \
         room another way: move old files off, or add a disk or another computer.",
        gib(free as f64),
        gib(per_day),
        if subject == THIS_DEVICE {
            "this device"
        } else {
            &name
        },
    );
    ValueItem::new(
        SELF_WATCH_SOURCE,
        ValueKind::Fyi,
        format!("{name} will be low on disk {when}"),
        body,
    )
    .with_dedup_key(format!("{ITEM_PREFIX}{subject}:{}", now / DAY))
}

/// Records today's readings and says, once for each disk, that it will soon be low.
pub fn pass(db: &Database, readings: &[Reading], now: i64) -> Result<()> {
    for r in readings {
        self_watch::note_disk(db, &r.subject, now, r.free_bytes)?;
        let days = self_watch::disk_days(db, &r.subject, now - WINDOW)?;
        let ahead = days_left(&days, r.free_bytes, r.total_bytes);
        let told_key = format!("{ITEM_PREFIX}{}", r.subject);
        let was_off = kept::list(db, RESULT)?
            .iter()
            .any(|o| o.subject == r.subject);
        match ahead {
            Some((left, per_day)) if left <= WARN_DAYS || (was_off && left <= CLEAR_DAYS) => {
                kept::note_off(db, RESULT, &r.subject, ASPECT, "filling", None, now)?;
                if self_watch::told_at(db, &told_key)?.is_none() {
                    let item = item(&r.subject, left, r.free_bytes, per_day, now);
                    let key = item.dedup_key.clone().unwrap_or_default();
                    hq_db::value_items::emit(db, &item)?;
                    if self_watch::item_raised(db, SELF_WATCH_SOURCE, &key)? {
                        self_watch::note_told(db, &told_key, now)?;
                    }
                }
            }
            _ if was_off => {
                kept::note_holds(db, RESULT, &r.subject, ASPECT)?;
                self_watch::forget_told(db, &told_key)?;
                let prefix = format!("{ITEM_PREFIX}{}:", r.subject);
                self_watch::expire_items(db, SELF_WATCH_SOURCE, &prefix, now)?;
            }
            _ => {}
        }
    }
    kept::note_checked(db, RESULT, now)?;
    Ok(())
}

/// The result as it stands, for `host_overview`: `None` before the first check.
pub fn view(db: &Database, now: i64) -> Option<Value> {
    let checked = kept::checked_at(db, RESULT).ok()??;
    let filling: Vec<String> = kept::list(db, RESULT)
        .ok()?
        .iter()
        .map(|o| name_of(&o.subject))
        .collect();
    Some(json!({
        "result": STATEMENT,
        "holds": (now - checked <= 60 * 60).then_some(filling.is_empty()),
        "filling": filling,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::types::ValueState;

    const NOW: i64 = 20_000 * DAY + 100;
    const G: u64 = 1024 * 1024 * 1024;

    fn items(db: &Database) -> Vec<ValueItem> {
        hq_db::value_items::list_by_state(db, ValueState::Pending).unwrap()
    }

    fn read(subject: &str, free: u64) -> Reading {
        Reading {
            subject: subject.into(),
            free_bytes: free * G,
            total_bytes: 500 * G,
        }
    }

    #[test]
    fn a_steady_fill_is_said_days_ahead_once_and_taken_back_after_a_cleanup() {
        let db = Database::open_memory().unwrap();
        for day in 0..3 {
            pass(&db, &[read("mac", 60 - 4 * day)], NOW + day as i64 * DAY).unwrap();
        }
        assert!(items(&db).is_empty(), "three days are not a rate yet");
        pass(&db, &[read("mac", 48)], NOW + 3 * DAY).unwrap();
        let told = items(&db);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].title, "mac will be low on disk in about 8 days");
        assert!(told[0].body.contains("48.0 GB free"), "{}", told[0].body);
        assert!(told[0].body.contains("about 4.0 GB a day"));
        assert!(told[0].is_device_only());
        pass(&db, &[read("mac", 44)], NOW + 4 * DAY).unwrap();
        assert_eq!(items(&db).len(), 1);
        for day in 5..12 {
            pass(&db, &[read("mac", 300)], NOW + day * DAY).unwrap();
        }
        assert!(items(&db).is_empty());
        assert_eq!(view(&db, NOW + 11 * DAY).unwrap()["holds"], true);
    }

    #[test]
    fn one_large_download_is_not_a_trend_and_a_low_disk_is_left_to_the_low_disk_notice() {
        let db = Database::open_memory().unwrap();
        for (day, free) in [200, 200, 120, 120, 120, 120].into_iter().enumerate() {
            pass(&db, &[read("mac", free)], NOW + day as i64 * DAY).unwrap();
        }
        assert!(items(&db).is_empty());
        for (day, free) in [30, 25, 20, 14, 9].into_iter().enumerate() {
            pass(&db, &[read("air", free)], NOW + day as i64 * DAY).unwrap();
        }
        let filling = view(&db, NOW + 4 * DAY).unwrap()["filling"].clone();
        assert_eq!(filling, json!([]), "under 15 GB it is no longer a forecast");
    }

    #[test]
    fn a_small_disk_keeps_a_tenth_and_a_rate_needs_days() {
        assert_eq!(floor_bytes(64 * G), 6.4 * GIB);
        assert_eq!(floor_bytes(1000 * G), 15.0 * GIB);
        assert_eq!(rate(&[(1, 10), (2, 8), (3, 6)]), None);
        assert_eq!(rate(&[(1, 10), (2, 8), (3, 6), (4, 4)]), Some(-2.0));
    }
}
