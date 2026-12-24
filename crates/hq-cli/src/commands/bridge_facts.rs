//! Pulling other devices' facts over the bridge (`docs/plans/host-state-tools.md`, slice S3).
//!
//! Every [`EVERY`] (and at once when a chat asks, through the request file `device-facts.pull`), each
//! paired device is asked for its `device-facts` report and what it says is recorded in the machine
//! registry beside the computers' (`hq_tools::machines::pulled`). A device that did not agree to
//! share is asked again only after [`NOT_SHARED_BACKOFF`]; one that agreed and is silent keeps its
//! last facts, which then read as old. Nothing here changes a device.

use super::{Control, asks::Asks};
use std::collections::HashMap;
use std::sync::Weak;
use std::time::{Duration, Instant};

/// How often every paired device is asked.
const EVERY: Duration = Duration::from_secs(10 * 60);
/// How often the request file is looked at where the system cannot say it changed.
const POLL: Duration = Duration::from_secs(2);
/// A device that has not agreed to share is left alone this long.
const NOT_SHARED_BACKOFF: Duration = Duration::from_secs(60 * 60);
/// Time for the bridge to find its peers after it starts.
const FIRST_AFTER: Duration = Duration::from_secs(30);

fn want_changed(last: &mut Option<std::time::SystemTime>) -> bool {
    let now = std::fs::metadata(hq_tools::machines::pulled::want_path())
        .and_then(|m| m.modified())
        .ok();
    let changed = now.is_some() && now != *last;
    *last = now;
    changed
}

pub(super) async fn run(control: Weak<Control>) {
    let mut seen = None;
    want_changed(&mut seen);
    let mut asks = Asks::new(&hq_tools::machines::pulled::want_path(), POLL);
    let mut next = Instant::now() + FIRST_AFTER;
    let mut not_shared: HashMap<String, Instant> = HashMap::new();
    loop {
        asks.wait(next.saturating_duration_since(Instant::now()))
            .await;
        let Some(c) = control.upgrade() else { return };
        let asked = want_changed(&mut seen);
        if !asked && Instant::now() < next {
            continue;
        }
        next = Instant::now() + EVERY;
        pull_all(&c, &mut not_shared, asked).await;
    }
}

async fn pull_all(c: &Control, not_shared: &mut HashMap<String, Instant>, asked: bool) {
    let db = c.bridge.db().clone();
    let Ok(peers) = hq_db::bridge::list(&db, false) else {
        return;
    };
    let due: Vec<_> = peers
        .into_iter()
        .filter(|p| {
            asked
                || not_shared
                    .get(&p.id)
                    .is_none_or(|at| at.elapsed() >= NOT_SHARED_BACKOFF)
        })
        .collect();
    // One slow or sleeping device does not hold the others: every ask runs at once, each bounded.
    let bridge = &c.bridge;
    let results = futures::future::join_all(due.iter().map(|p| async move {
        let got = hq_bridge::facts::fetch_facts(bridge, &p.id).await;
        (p, got)
    }))
    .await;
    for (p, got) in results {
        let now = chrono::Utc::now().timestamp();
        let (db, label) = (db.clone(), p.label.clone());
        match got {
            Ok(body) => {
                let kept = tokio::task::spawn_blocking(move || {
                    hq_tools::machines::pulled::record(&db, &label, &body, now)
                })
                .await;
                if !matches!(kept, Ok(Ok(_))) {
                    tracing::warn!(peer = %p.label, "a device's facts were not kept");
                }
                not_shared.remove(&p.id);
            }
            Err(e) if e.to_string().contains("not agreed") => {
                not_shared.insert(p.id.clone(), Instant::now());
            }
            Err(_) => {
                let _ = tokio::task::spawn_blocking(move || {
                    hq_tools::machines::pulled::silent(&db, &label, now)
                })
                .await;
                not_shared.remove(&p.id);
            }
        }
    }
}
