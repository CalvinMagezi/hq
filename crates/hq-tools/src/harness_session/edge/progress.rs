//! Live progress event hook and network-connectivity pause gate for native `hq-edge` sessions.
//!
//! `hq-web` installs a progress listener at router startup so every phase transition, file touch,
//! diff update, and network pause/resume is pushed immediately over `/ws` (zero client polling).
//! Android's `ConnectivityManager.NetworkCallback` calls `POST /api/edge/network`, which flips
//! [`set_network_online`] so running edge sessions pause cleanly without retry storms.

use hq_db::Database;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::Notify;

/// Live progress snapshot pushed over the daemon event stream for an `hq-edge` session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeProgressEvent {
    pub session_id: String,
    pub phase: String,
    pub repo: String,
    pub branch: String,
    pub files_touched: Vec<String>,
    pub files_touched_count: usize,
    pub started_at: i64,
    pub pr_url: Option<String>,
    pub blocked_reason: Option<String>,
    pub owner_thread: Option<String>,
    pub network_paused: bool,
    pub diff: Option<serde_json::Value>,
}

type ProgressListener = Arc<dyn Fn(&EdgeProgressEvent) + Send + Sync>;

static LISTENER: LazyLock<Mutex<Option<ProgressListener>>> = LazyLock::new(Default::default);
static GATE: LazyLock<Arc<NetworkGate>> = LazyLock::new(|| Arc::new(NetworkGate::default()));

/// Connectivity flag plus a wakeup for paused sessions. The process shares one ([`global_gate`]);
/// tests build their own so parallel tests cannot flip each other's state.
pub struct NetworkGate {
    online: AtomicBool,
    notify: Notify,
}

impl Default for NetworkGate {
    fn default() -> Self {
        Self {
            online: AtomicBool::new(true),
            notify: Notify::new(),
        }
    }
}

impl NetworkGate {
    pub fn is_online(&self) -> bool {
        self.online.load(Ordering::Acquire)
    }

    /// Returns the previous online state and wakes paused waiters when connectivity returns.
    pub fn set_online(&self, online: bool) -> bool {
        let prev = self.online.swap(online, Ordering::AcqRel);
        if online {
            self.notify.notify_waiters();
        }
        prev
    }

    /// Suspends without polling until the gate is online.
    pub async fn wait_online(&self) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            // notify_waiters only wakes registered waiters, so register before the re-check.
            notified.as_mut().enable();
            if self.is_online() {
                return;
            }
            notified.await;
        }
    }
}

/// The process-wide gate the host network callback drives.
pub fn global_gate() -> Arc<NetworkGate> {
    GATE.clone()
}

/// Installs (or clears) the process-wide listener for live `hq-edge` progress events.
pub fn set_progress_listener(listener: Option<ProgressListener>) {
    *LISTENER.lock().unwrap_or_else(|e| e.into_inner()) = listener;
}

/// Emits a progress event to the registered listener, if any.
pub fn emit(event: &EdgeProgressEvent) {
    let listener = LISTENER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(cb) = listener {
        cb(event);
    }
}

/// Builds and emits a fresh [`EdgeProgressEvent`] from the current database and in-memory state.
pub fn emit_for_session(db: &Arc<Database>, session_id: &str) {
    if let Some(ev) = snapshot_for_session(db, session_id) {
        emit(&ev);
    }
}

/// Reads the current progress snapshot for `session_id` from SQLite and in-memory logs/diffs.
pub fn snapshot_for_session(db: &Arc<Database>, session_id: &str) -> Option<EdgeProgressEvent> {
    let key = session_id.to_string();
    let (edge, harness) = db
        .with_conn(move |c| {
            let e = hq_db::edge_sessions::get(c, &key)?;
            let h = hq_db::harness_sessions_registry::get(c, &key)?;
            Ok((e, h))
        })
        .ok()?;
    let edge = edge?;
    let files_touched = super::logs::files_touched(session_id);
    let files_touched_count = files_touched.len();
    let diff = super::diff_payload(&edge);
    let started_at = harness
        .as_ref()
        .and_then(|h| {
            chrono::DateTime::parse_from_rfc3339(&h.created_at)
                .ok()
                .map(|dt| dt.timestamp())
                .or_else(|| {
                    chrono::NaiveDateTime::parse_from_str(&h.created_at, "%Y-%m-%d %H:%M:%S")
                        .ok()
                        .map(|ndt| ndt.and_utc().timestamp())
                })
        })
        .unwrap_or_else(|| chrono::Utc::now().timestamp());
    let owner_thread = harness.and_then(|h| h.owner_thread);
    let phase_terminal = super::phase::Phase::parse(&edge.phase)
        .map(|p| p.is_terminal())
        .unwrap_or(false);
    Some(EdgeProgressEvent {
        session_id: edge.session_id,
        phase: edge.phase,
        repo: edge.repo,
        branch: edge.branch,
        files_touched,
        files_touched_count,
        started_at,
        pr_url: edge.pr_url,
        blocked_reason: edge.blocked_reason,
        owner_thread,
        network_paused: !phase_terminal && !is_network_online(),
        diff,
    })
}

/// Returns whether the host/phone currently reports network connectivity.
pub fn is_network_online() -> bool {
    GATE.is_online()
}

/// Updates connectivity state from the host/Android network callback and wakes any paused sessions
/// when connectivity returns. Returns the previous online state.
pub fn set_network_online(online: bool) -> bool {
    GATE.set_online(online)
}

/// Suspends without polling or burning CPU until [`is_network_online`] becomes true.
pub async fn wait_for_network() {
    GATE.wait_online().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[tokio::test]
    async fn wait_online_pauses_until_online_without_busy_loop() {
        let gate = Arc::new(NetworkGate::default());
        gate.set_online(false);
        assert!(!gate.is_online());

        let woken = Arc::new(AtomicUsize::new(0));
        let (w, g) = (woken.clone(), gate.clone());
        let handle = tokio::spawn(async move {
            g.wait_online().await;
            w.fetch_add(1, Ordering::SeqCst);
        });

        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        assert_eq!(woken.load(Ordering::SeqCst), 0);

        gate.set_online(true);
        handle.await.unwrap();
        assert_eq!(woken.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn wait_online_returns_immediately_when_online() {
        let gate = NetworkGate::default();
        tokio::time::timeout(std::time::Duration::from_millis(200), gate.wait_online())
            .await
            .expect("online must not block");
    }

    #[tokio::test]
    async fn wait_online_survives_flip_between_check_and_await() {
        let gate = Arc::new(NetworkGate::default());
        for _ in 0..50 {
            gate.set_online(false);
            let g = gate.clone();
            let waiter = tokio::spawn(async move { g.wait_online().await });
            tokio::task::yield_now().await;
            gate.set_online(true);
            tokio::time::timeout(std::time::Duration::from_millis(500), waiter)
                .await
                .expect("wakeup lost")
                .unwrap();
        }
    }

    #[test]
    fn gates_do_not_share_state() {
        let (a, b) = (NetworkGate::default(), NetworkGate::default());
        a.set_online(false);
        assert!(!a.is_online());
        assert!(b.is_online());
    }
}
