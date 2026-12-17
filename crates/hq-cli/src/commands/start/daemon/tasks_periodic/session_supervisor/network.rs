//! A helper whose connection dropped is held, not finished. The agent CLI prints a transport
//! error and goes quiet or exits, which the host reads as a finished turn; nothing here lets that
//! reach the task, the review pipeline or the owner as "done". The helper waits until the link
//! has stayed up (5 s, then 30 s, 2 min, 5 min, spaced from the last try), is started again
//! through the ordinary paths (a fixed prompt typed to a live pane, `harness_session_resume` for
//! an exited one), and after six tries or six hours is parked: the task blocked and the owner told
//! once. Who decides and how long to wait is `hq_tools::harness_session::network_drop`; this is
//! the daemon's side: read the events, probe the link, act, write down what was done.
//!
//! The probe asks the machine this daemon runs on whether the lane's own provider host answers.
//! A helper on another computer behind a bridge is judged by that link too, which is a limit
//! (`docs/techdebt/network-hold-probes-the-hub.md`).

use super::*;
use hq_db::harness_sessions_registry::SessionEvent;
use hq_tools::harness_session::network_drop::{
    self as nd, EVENT_HOLD, EVENT_PARKED, EVENT_RELEASED, EVENT_RETRY, Ev, Step, Streak, Why,
};
use std::sync::{LazyLock, Mutex};

/// Retries one sweep may make, so recovery cannot use up the sweep it runs in.
const MAX_RETRIES_PER_SWEEP: usize = 2;
/// A probe result is reused for this long, so several held helpers cost one connection test.
const PROBE_TTL_SECS: i64 = 20;
/// Longest one probe may take, name lookup included.
const PROBE_LIMIT: Duration = Duration::from_secs(6);

/// Whether a lane's provider host answers: the lane name in, yes or no out.
pub(super) type Probe = Arc<dyn Fn(&str) -> bool + Send + Sync>;
type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;
/// Per-lane memory shared by every clone of a `Link`.
type Shared<T> = Arc<Mutex<HashMap<String, T>>>;

/// When the link to each lane's provider was first seen up without a break, and the last probe.
/// Process memory only: a restarted daemon starts the clock again, so a retry comes a little late.
static UP: LazyLock<Shared<i64>> = LazyLock::new(Default::default);
static LAST: LazyLock<Shared<(i64, bool)>> = LazyLock::new(Default::default);

/// What the daemon knows of the link: a probe, a clock and the memory above.
#[derive(Clone)]
pub(super) struct Link {
    probe: Probe,
    clock: Clock,
    up: Shared<i64>,
    last: Shared<(i64, bool)>,
    ttl: i64,
}

impl Link {
    pub(super) fn real() -> Link {
        Link {
            probe: Arc::new(|harness| nd::reachable(nd::probe_hosts(harness))),
            clock: Arc::new(|| chrono::Utc::now().timestamp()),
            up: UP.clone(),
            last: LAST.clone(),
            ttl: PROBE_TTL_SECS,
        }
    }

    /// A link a test drives: its own memory, no reuse of a probe, and a clock it moves.
    #[cfg(test)]
    pub(super) fn scripted(probe: Probe, clock: Arc<dyn Fn() -> i64 + Send + Sync>) -> Link {
        Link {
            probe,
            clock,
            up: Default::default(),
            last: Default::default(),
            ttl: 0,
        }
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    /// How long the lane's link has been up without a break, `None` when it is down now.
    async fn up_for(&self, harness: &str) -> Option<Duration> {
        let now = self.now();
        let cached = self
            .last
            .lock()
            .ok()
            .and_then(|m| m.get(harness).copied())
            .filter(|(at, _)| now - at < self.ttl);
        let ok = match cached {
            Some((_, ok)) => ok,
            None => {
                let (probe, lane) = (self.probe.clone(), harness.to_string());
                let ok = tokio::time::timeout(
                    PROBE_LIMIT,
                    tokio::task::spawn_blocking(move || (probe.as_ref())(&lane)),
                )
                .await
                .is_ok_and(|r| r.unwrap_or(false));
                if let Ok(mut m) = self.last.lock() {
                    m.insert(harness.to_string(), (now, ok));
                }
                ok
            }
        };
        let mut up = self.up.lock().ok()?;
        if !ok {
            up.remove(harness);
            return None;
        }
        let since = *up.entry(harness.to_string()).or_insert(now);
        Some(Duration::from_secs((now - since).max(0) as u64))
    }
}

fn events_of(db: &Database, id: &str) -> Vec<SessionEvent> {
    let id = id.to_string();
    db.with_conn(move |c| registry::list_events(c, &id, 500))
        .unwrap_or_default()
}

fn streak_of(db: &Database, id: &str) -> Streak {
    let events = events_of(db, id);
    let evs: Vec<Ev<'_>> = events
        .iter()
        .filter_map(|e| {
            Some(Ev {
                kind: &e.kind,
                at: power_cut::at(&e.created_at)?,
            })
        })
        .collect();
    nd::streak(&evs)
}

fn hold(db: &Database, row: &registry::HarnessSessionRow, line: &str, seq: Option<u64>) {
    record_event(
        db,
        &row.id,
        EVENT_HOLD,
        serde_json::json!({ "line": line, "harness": row.harness, "seq": seq }),
    );
    tracing::info!(session = %row.id, "session-supervisor: a helper's connection dropped, holding it until the link is steady");
}

fn release(db: &Database, id: &str, how: &str) {
    record_event(db, id, EVENT_RELEASED, serde_json::json!({ "how": how }));
}

/// The helper is told to carry on, or its session resumed, once. The try is written down first,
/// so a try that never lands still counts toward the cap.
fn tried(db: &Database, id: &str, how: &str, step: usize) {
    record_event(
        db,
        id,
        EVENT_RETRY,
        serde_json::json!({ "how": how, "n": step + 1 }),
    );
}

/// Gives up: the task is blocked, the lead and the owner are told once, and nothing more is done.
fn park(db: &Database, row: &registry::HarnessSessionRow, why: Why, seq: Option<u64>) {
    record_event(
        db,
        &row.id,
        EVENT_PARKED,
        serde_json::json!({ "why": why.words(), "seq": seq }),
    );
    release(db, &row.id, "parked");
    let link = record_on_task(db, row, Event::NetworkParked);
    let excerpt = "It lost its network connection and HQ could not get it going again.";
    if let Err(e) =
        hq_tools::a2a::report_to_parent(db, row, "stopped: its network dropped", excerpt)
    {
        tracing::warn!(session = %row.id, error = %e, "session-supervisor: could not report to the parent");
    }
    report_to_observers(db, row, "error", "stopped: its network dropped", excerpt);
    let label = session_label(row);
    let item = ValueItem::new(
        "session-supervisor",
        ValueKind::ActionNeeded,
        format!("Helper '{label}' lost its connection and was parked"),
        format!(
            "Session {} on {} is not finished: its network connection dropped and {}. HQ stopped trying. When your connection is steady, continue it with `harness_session_resume`.{}",
            row.id,
            row.host,
            why.words(),
            task_line(link.as_ref()),
        ),
    )
    .with_dedup_key(format!("session-network-parked-{}", row.id))
    .with_link(session_page(&row.id));
    let _ = hq_db::value_items::emit(db, &item);
    refresh_digest(db);
    tracing::warn!(session = %row.id, "session-supervisor: a helper was parked after its network dropped");
}

/// A live helper: true when its screen shows a dropped connection (or HQ gave up on one) and it
/// is held, so the caller neither calls it finished nor redirects it as stalled. False for
/// anything else, which goes through the ordinary alerts.
pub(super) async fn hold_live(
    db: &Database,
    row: &registry::HarnessSessionRow,
    agent: &AgentInfo,
    screen: &str,
    (link, resolve): (&Link, &HostResolver),
) -> bool {
    // A helper that is working has its own retry; one at a dialog is the blocked path's.
    if agent.launch_pending
        || agent.exited
        || !matches!(
            agent.status,
            AgentStatus::Done | AgentStatus::Idle | AgentStatus::Unknown
        )
    {
        return false;
    }
    let seq = agent.state_change_seq;
    let st = streak_of(db, &row.id);
    let Some(line) = nd::detect(screen) else {
        if st.open {
            release(db, &row.id, "recovered");
        }
        return false;
    };
    if st.said_done {
        return false;
    }
    if st.parked {
        // Left as it is until the helper moves; then a drop is a new streak.
        let parked_at = db
            .with_conn(|c| registry::last_event_detail(c, &row.id, EVENT_PARKED))
            .ok()
            .flatten()
            .and_then(|d| serde_json::from_str::<serde_json::Value>(&d).ok())
            .and_then(|d| d["seq"].as_u64());
        if parked_at == Some(seq) {
            return true;
        }
    }
    let st = if st.open {
        st
    } else {
        hold(db, row, &line, Some(seq));
        streak_of(db, &row.id)
    };
    let up = link.up_for(&row.harness).await;
    match nd::plan(&st, link.now(), up) {
        Step::Wait => {}
        Step::Park(why) => park(db, row, why, Some(seq)),
        Step::Retry => {
            tried(db, &row.id, "typed", st.retries);
            if type_prompt(row, resolve).await {
                release(db, &row.id, "retried");
                tracing::info!(session = %row.id, "session-supervisor: a held helper was told to carry on");
            }
        }
    }
    true
}

async fn type_prompt(row: &registry::HarnessSessionRow, resolve: &HostResolver) -> bool {
    let (resolve, host_name, agent) = (resolve.clone(), row.host.clone(), row.agent_name.clone());
    tokio::task::spawn_blocking(move || {
        let host = (resolve.as_ref())(&host_name).ok()?;
        host.submit(&agent, nd::RETRY_PROMPT).ok()
    })
    .await
    .ok()
    .flatten()
    .is_some()
}

/// A helper whose process ended with a dropped connection on its last screen: held, and nothing
/// about its exit is told to the task, the chat, the pipeline or the owner. True when held.
pub(super) fn on_exit(db: &Database, row: &registry::HarnessSessionRow, screen: &str) -> bool {
    // A one-shot stack run is never resumed, and a session with nothing to go on has no work to lose.
    if row.origin == registry::ORIGIN_STACK || (row.mission_id.is_none() && row.goal.is_none()) {
        return false;
    }
    let Some(line) = nd::detect(screen) else {
        return false;
    };
    if streak_of(db, &row.id).said_done {
        return false;
    }
    hold(db, row, &line, None);
    true
}

/// Starts held sessions whose process had ended, once the link has stayed up long enough, or
/// parks them. Cheap when nothing is held: one query.
pub(super) async fn resume_exited(db: &Database, link: &Link) {
    let ids = db
        .with_conn(|c| registry::ids_with_open_pair(c, EVENT_HOLD, EVENT_RELEASED))
        .unwrap_or_default();
    let mut tries = 0;
    for id in ids {
        let Some(row) = db.with_conn(|c| registry::get(c, &id)).ok().flatten() else {
            continue;
        };
        match row.status.as_str() {
            // A live one is handled where its screen is read.
            registry::STATUS_RUNNING => continue,
            registry::STATUS_EXITED => {}
            _ => {
                release(db, &id, "ended");
                continue;
            }
        }
        let st = streak_of(db, &id);
        let up = link.up_for(&row.harness).await;
        match nd::plan(&st, link.now(), up) {
            Step::Wait => {}
            Step::Park(why) => park(db, &row, why, None),
            Step::Retry if tries >= MAX_RETRIES_PER_SWEEP => {}
            Step::Retry => {
                tries += 1;
                tried(db, &id, "resumed", st.retries);
                let arc = Arc::new(db.clone());
                match hq_tools::harness_session::resume(&arc, &id, Some(nd::RETRY_PROMPT)).await {
                    Ok(_) => {
                        release(db, &id, "retried");
                        tracing::info!(session = %id, "session-supervisor: a helper held for its network was started again");
                    }
                    Err(e) => {
                        tracing::warn!(session = %id, error = %e, "session-supervisor: a held helper could not be started again");
                        record_event(
                            db,
                            &id,
                            "net_retry_failed",
                            serde_json::json!({ "error": e.to_string().chars().take(200).collect::<String>() }),
                        );
                    }
                }
            }
        }
    }
}
