//! A computer under its free disk space reaches Needs you, with what HQ could give back there.
//!
//! After a machine's facts are recorded (`machines::record`), one that is under the space it keeps
//! (`BreachKind::DiskLow`) is asked for a look (no card, nothing removed) and one Fyi item per
//! computer is raised through `value_items::emit`: it counts against the daily nudge budget, is
//! dropped (not queued) once the budget is spent, and is shown on the owner's own devices only. It
//! names the computer and sizes, never a path. It offers `host_clean`, which shows what goes and
//! asks once. A computer that is back above its target settles the item. Nothing here removes
//! anything: the playbook waits for the owner's word and a card (`crate::host_clean`).

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use anyhow::Result;
use hq_core::machine_clean::{CleanLook, size_words};
use hq_core::machine_facts::{BreachKind, DEFAULT_MIN_FREE_GIB};
use hq_core::types::{HOST_DISK_SOURCE, ValueItem, ValueKind};
use hq_db::Database;
use hq_db::machines::Machine;

/// Longest a computer's name is carried into an item, in characters.
const MAX_NAME: usize = 60;
/// A look walks folders, so a computer that stays low is looked at this often, not every pass.
const LOOK_EVERY_SECS: i64 = 30 * 60;

fn last_looks() -> &'static Mutex<HashMap<String, i64>> {
    static MAP: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect()
}

fn is_this_computer(host: &str) -> bool {
    host == hq_core::config::NATIVE_HOST || host == hq_core::config::LOCAL_HOST
}

/// The item for one computer: how low it is, what HQ could give back and how to ask for it.
pub fn item_for(host: &str, look: &CleanLook) -> ValueItem {
    let name = plain(host);
    let (subject, where_) = if is_this_computer(host) {
        (
            "This computer is low on disk space".to_string(),
            "this computer".to_string(),
        )
    } else {
        (format!("{name} is low on disk space"), name.clone())
    };
    let free = look.free_bytes.map_or_else(
        || "Little disk is left".to_string(),
        |f| format!("Only {} is free", size_words(f)),
    );
    let need = look.short_by(DEFAULT_MIN_FREE_GIB);
    let suggested = look.suggest(need);
    let body = if look.candidates.is_empty() {
        format!(
            "{free} on {where_}, and HQ keeps {DEFAULT_MIN_FREE_GIB:.0} GB free. HQ has nothing it may clean there: no finished helper checkouts and no tool caches it knows. The space is held by something HQ does not manage."
        )
    } else {
        let wanted: u64 = look
            .candidates
            .iter()
            .filter(|c| suggested.contains(&c.id))
            .fold(0u64, |a, c| a.saturating_add(c.bytes));
        let download = look.candidates.iter().any(|c| {
            suggested.contains(&c.id) && c.rebuild == hq_core::machine_clean::Rebuild::Download
        });
        format!(
            "{free} on {where_}, and HQ keeps {DEFAULT_MIN_FREE_GIB:.0} GB free. About {} could be given back there ({} of it would bring it back to target{}). Say \"clean up the disk on {name}\" to HQ in chat (host_clean): it shows you what goes and what each costs to get back, and asks you once before it removes anything.",
            size_words(look.reclaimable_bytes()),
            size_words(wanted),
            if download {
                ", and part of that is downloaded again later, which uses data"
            } else {
                ", all of it made again by compiling, with no data"
            },
        )
    };
    let mut item = ValueItem::new(HOST_DISK_SOURCE, ValueKind::Fyi, subject, body);
    item.dedup_key = Some(hq_db::host_disk::key(host));
    item
}

/// Whether the stored facts of `m` say the disk is under its target.
pub fn is_low(m: &Machine) -> bool {
    super::stored_breaches(m)
        .iter()
        .any(|b| b.kind == BreachKind::DiskLow)
}

/// Raises the item for a low computer and settles it for one that is not. `ask_look` (the host's
/// `host.clean_look`) is called only for a low computer, at most every [`LOOK_EVERY_SECS`].
pub fn pass_one(
    db: &Database,
    ask_look: impl FnOnce() -> Option<serde_json::Value>,
    m: &Machine,
    now: i64,
) -> Result<()> {
    if !m.reachable() {
        // A machine that does not answer says nothing: its item stays as it was.
        return Ok(());
    }
    if !is_low(m) {
        let settled: HashSet<String> = [m.id.clone()].into();
        hq_db::host_disk::settle(db, &settled, chrono::Utc::now())?;
        last_looks()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&m.id);
        return Ok(());
    }
    {
        let mut looks = last_looks().lock().unwrap_or_else(|e| e.into_inner());
        if looks
            .get(&m.id)
            .is_some_and(|at| now - *at < LOOK_EVERY_SECS)
        {
            return Ok(());
        }
        looks.insert(m.id.clone(), now);
    }
    let Some(raw) = ask_look() else {
        // An older host cannot say what it could give back; the low disk is still in the registry.
        return Ok(());
    };
    let Ok(look) = serde_json::from_value::<CleanLook>(raw) else {
        return Ok(());
    };
    hq_db::value_items::emit(db, &item_for(&m.id, &look))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::machine_clean::{Candidate, Kind, Rebuild, SCHEMA};

    const GB: u64 = 1024 * 1024 * 1024;

    fn look(free: u64, items: &[(&str, u64, Rebuild)]) -> CleanLook {
        CleanLook {
            schema: SCHEMA,
            taken_at: 1,
            candidates: items
                .iter()
                .map(|(id, b, r)| Candidate {
                    id: (*id).into(),
                    kind: Kind::Cache,
                    label: (*id).into(),
                    bytes: *b,
                    exact: true,
                    rebuild: *r,
                })
                .collect(),
            kept: vec![],
            free_bytes: Some(free),
        }
    }

    #[test]
    fn the_item_names_the_computer_the_amount_and_the_way_to_ask() {
        let l = look(
            9 * GB,
            &[
                ("target:app/a", 12 * GB, Rebuild::Compute),
                ("cache:npm", 3 * GB, Rebuild::Download),
            ],
        );
        let item = item_for("macbook", &l);
        assert_eq!(item.title, "macbook is low on disk space");
        assert!(item.body.contains("Only 9.0 GB is free"), "{}", item.body);
        assert!(item.body.contains("15 GB"));
        assert!(item.body.contains("15.0 GB could be given back"));
        assert!(item.body.contains("\"clean up the disk on macbook\""));
        assert!(item.body.contains("asks you once"));
        assert!(
            item.body.contains("all of it made again by compiling"),
            "the plan stays on compute when that is enough: {}",
            item.body
        );
        assert_eq!(item.dedup_key.as_deref(), Some("host-disk:macbook"));
        assert_eq!(item.kind, ValueKind::Fyi);
        assert!(item.is_device_only() && item.counts_against_nudge_budget());
    }

    #[test]
    fn a_plan_that_needs_a_download_says_it_uses_data() {
        let l = look(
            9 * GB,
            &[
                ("target:app/a", 2 * GB, Rebuild::Compute),
                ("cache:npm", 8 * GB, Rebuild::Download),
            ],
        );
        assert!(item_for("mac", &l).body.contains("uses data"));
    }

    #[test]
    fn a_low_disk_with_nothing_to_clean_says_so_and_this_computer_reads_plainly() {
        let l = look(5 * GB, &[]);
        let item = item_for(hq_core::config::NATIVE_HOST, &l);
        assert_eq!(item.title, "This computer is low on disk space");
        assert!(item.body.contains("nothing it may clean"));
        assert!(!item.body.contains("host_clean"));
    }

    #[test]
    fn a_name_is_stripped_of_control_characters_and_cut() {
        let long = format!("mac\u{7}{}", "x".repeat(200));
        let item = item_for(&long, &look(GB, &[("cache:pip", GB, Rebuild::Download)]));
        assert!(!item.title.contains('\u{7}') && !item.body.contains('\u{7}'));
        assert!(item.title.chars().count() < 100);
    }
}
