//! One answer to "did the database change?", so a watcher sleeps instead of polling.
//!
//! About fifteen background loops used to look at the database on their own timer (3 to 30
//! seconds), most of them to find that nothing had happened. On a phone every one of those is a
//! wake. A [`ChangeHub`] sits beside each database file and tells them all at once:
//!
//! - A write made through [`crate::Database::with_conn`] in this process is noticed straight away
//!   (the connection's change counter moved), with no polling at all.
//! - A write by another process (the `hq` command line, a bridge) is noticed by one thread that
//!   reads `PRAGMA data_version` every [`SLOW_CHECK`], or every [`FAST_CHECK`] while something
//!   holds [`ChangeHub::hold_fast`] (an open client). That thread starts only when the first
//!   watcher subscribes, and it parks the rest of the time.
//!
//! A watcher takes a [`Changes`] from [`crate::Database::changes`] and calls
//! [`Changes::wait`] with the longest it is willing to go without looking anyway (for a deadline
//! the database does not hold, such as a lapse time). Several writes close together come back as
//! one change.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use tokio::sync::watch;

/// How often another process's writes are looked for while no client is connected.
pub const SLOW_CHECK: Duration = Duration::from_secs(30);

/// How often they are looked for while a client holds [`ChangeHub::hold_fast`].
pub const FAST_CHECK: Duration = Duration::from_secs(2);

/// The longest a watcher that has no deadline of its own goes without looking, in case a change
/// went unseen (a write by a process that does not announce, a lost wake).
pub const IDLE_FALLBACK: Duration = Duration::from_secs(600);

/// How long a watcher lets a burst of writes settle before it looks, so a note import is one
/// pass and not hundreds.
pub const SETTLE: Duration = Duration::from_millis(300);

/// Where another process's writes are looked for: a database file, or a shared in-memory one.
#[derive(Clone)]
pub(crate) struct Source {
    pub(crate) connection_string: String,
}

pub struct ChangeHub {
    tx: watch::Sender<u64>,
    source: Source,
    fast: AtomicUsize,
    started: AtomicBool,
    /// Set by `park`'s waker so the thread re-reads its interval at once.
    nudge: Mutex<bool>,
    cv: Condvar,
}

impl ChangeHub {
    pub(crate) fn new(source: Source) -> Arc<Self> {
        let (tx, _) = watch::channel(0);
        Arc::new(Self {
            tx,
            source,
            fast: AtomicUsize::new(0),
            started: AtomicBool::new(false),
            nudge: Mutex::new(false),
            cv: Condvar::new(),
        })
    }

    /// Says something changed in this process. Called by the database wrapper after a write.
    pub fn announce(&self) {
        self.tx.send_modify(|v| *v = v.wrapping_add(1));
    }

    /// A watcher's view. Starts the thread that looks for other processes' writes, once.
    pub fn subscribe(self: &Arc<Self>) -> Changes {
        self.start_thread();
        let mut rx = self.tx.subscribe();
        rx.mark_unchanged();
        Changes { rx }
    }

    /// While the guard lives, other processes' writes are looked for every [`FAST_CHECK`].
    /// Hold it for the length of a client connection.
    pub fn hold_fast(self: &Arc<Self>) -> FastGuard {
        self.start_thread();
        self.fast.fetch_add(1, Ordering::SeqCst);
        self.wake_thread();
        FastGuard { hub: self.clone() }
    }

    fn wake_thread(&self) {
        *self.nudge.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.cv.notify_one();
    }

    fn start_thread(self: &Arc<Self>) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        // Opened and read here, not on the thread: a write made as soon as the caller has
        // subscribed must count as a change, however late the thread is scheduled.
        let Ok(conn) = rusqlite::Connection::open(&self.source.connection_string) else {
            return;
        };
        let _ = conn.busy_timeout(Duration::from_secs(1));
        let seen = data_version(&conn);
        // The thread holds only a weak handle: it ends when the last database clone is dropped.
        let weak = Arc::downgrade(self);
        let spawned = std::thread::Builder::new()
            .name("hq-db-changes".into())
            .spawn(move || watch_data_version(weak, conn, seen));
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "could not start the database change thread");
            self.started.store(false, Ordering::SeqCst);
        }
    }
}

/// Counts a connected client for as long as it lives.
pub struct FastGuard {
    hub: Arc<ChangeHub>,
}

impl Drop for FastGuard {
    fn drop(&mut self) {
        self.hub.fast.fetch_sub(1, Ordering::SeqCst);
    }
}

/// How long a watcher may sleep when its work has a deadline the database does not announce
/// (a retry time, a claim that goes stale): until then, but never under a second (a loop does not
/// spin) and never over `ceiling` (a lost wake costs at most that).
pub fn sleep_until(next_in_secs: Option<i64>, ceiling: Duration) -> Duration {
    match next_in_secs {
        Some(secs) => Duration::from_secs(secs.max(1) as u64).min(ceiling),
        None => ceiling,
    }
}

/// What a watcher waits on.
pub struct Changes {
    rx: watch::Receiver<u64>,
}

impl Changes {
    /// Waits until the database changed or `at_most` passed, then lets a burst of writes settle.
    /// True when it was a change. A change made before the call counts.
    pub async fn wait(&mut self, at_most: Duration) -> bool {
        let changed = matches!(
            tokio::time::timeout(at_most, self.rx.changed()).await,
            Ok(Ok(()))
        );
        if changed {
            tokio::time::sleep(SETTLE).await;
            self.rx.mark_unchanged();
        }
        changed
    }
}

fn data_version(conn: &rusqlite::Connection) -> Option<i64> {
    conn.query_row("PRAGMA data_version", [], |r| r.get(0)).ok()
}

/// The thread body: read `PRAGMA data_version` on a connection of its own and announce a change
/// when it moves. Another connection's commit moves it, this process's pooled ones included, so a
/// write already announced by the wrapper is announced once more, which a watcher folds in.
fn watch_data_version(
    hub: std::sync::Weak<ChangeHub>,
    conn: rusqlite::Connection,
    mut seen: Option<i64>,
) {
    loop {
        let Some(h) = hub.upgrade() else {
            return;
        };
        let wait = if h.fast.load(Ordering::SeqCst) > 0 {
            FAST_CHECK
        } else {
            SLOW_CHECK
        };
        {
            let guard = h.nudge.lock().unwrap_or_else(|e| e.into_inner());
            let (mut guard, _) =
                h.cv.wait_timeout_while(guard, wait, |nudged| !*nudged)
                    .unwrap_or_else(|e| e.into_inner());
            *guard = false;
        }
        let now = data_version(&conn);
        if now != seen {
            seen = now;
            h.announce();
        }
    }
}

/// The path a file database is opened at, for the change thread.
pub(crate) fn source_for_file(path: &std::path::Path) -> Source {
    Source {
        connection_string: PathBuf::from(path).to_string_lossy().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    #[tokio::test]
    async fn a_write_in_this_process_wakes_a_watcher_at_once() {
        let db = Database::open_memory().unwrap();
        let mut changes = db.changes();
        db.with_conn(|c| Ok(c.execute_batch("CREATE TABLE t_changes (a INTEGER)")?))
            .unwrap();
        db.with_conn(|c| Ok(c.execute("INSERT INTO t_changes VALUES (1)", [])?))
            .unwrap();
        assert!(changes.wait(Duration::from_secs(5)).await);
    }

    #[tokio::test]
    async fn a_read_wakes_nobody() {
        let db = Database::open_memory().unwrap();
        let mut changes = db.changes();
        db.with_conn(|c| Ok(c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0))?))
            .unwrap();
        assert!(!changes.wait(Duration::from_millis(400)).await);
    }

    #[tokio::test]
    async fn a_burst_of_writes_is_one_change() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| Ok(c.execute_batch("CREATE TABLE t_burst (a INTEGER)")?))
            .unwrap();
        let mut changes = db.changes();
        for i in 0..20 {
            db.with_conn(|c| Ok(c.execute("INSERT INTO t_burst VALUES (?1)", [i])?))
                .unwrap();
        }
        assert!(changes.wait(Duration::from_secs(5)).await);
        assert!(!changes.wait(Duration::from_millis(400)).await);
    }

    #[tokio::test]
    async fn another_process_s_write_is_found_while_a_client_is_connected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.db");
        let db = Database::open(&path).unwrap();
        let _client = db.hold_fast_checks();
        let mut changes = db.changes();
        // A plain connection stands for the other process: the pool never sees this write.
        let other = rusqlite::Connection::open(&path).unwrap();
        other
            .execute(
                "INSERT INTO sync_state (path, content_hash, modified_at, synced_at) \
                 VALUES ('x.md', 'h', 1, 2)",
                [],
            )
            .unwrap();
        assert!(
            changes.wait(FAST_CHECK * 3).await,
            "data_version moved, so a connected client's watchers are told within a few seconds"
        );
    }
}

#[cfg(test)]
mod call_tests {
    use crate::Database;
    use std::time::{Duration, Instant};

    #[tokio::test]
    async fn call_runs_the_closure_off_the_async_worker() {
        let db = Database::open_memory().unwrap();
        let n = db
            .call(|c| Ok(c.query_row("SELECT 41 + 1", [], |r| r.get::<_, i64>(0))?))
            .await
            .unwrap();
        assert_eq!(n, 42);
    }

    /// A writer in another process holds the lock: an interactive caller gives up at its own
    /// wait, and the connection goes back to the long wait for the next user.
    #[test]
    fn a_waiting_caller_gives_up_early_and_the_pool_keeps_its_long_wait() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.db");
        let db = Database::open(&path).unwrap();
        let other = rusqlite::Connection::open(&path).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let started = Instant::now();
        let out = db.with_conn_waiting(Duration::from_millis(300), |c| {
            Ok(c.execute(
                "INSERT INTO sync_state (path, content_hash, modified_at, synced_at) \
                 VALUES ('w.md', 'h', 1, 2)",
                [],
            )?)
        });
        assert!(out.is_err(), "the lock is held, so the write is refused");
        assert!(started.elapsed() < Duration::from_secs(5));
        other.execute_batch("ROLLBACK").unwrap();
        let wait: i64 = db
            .with_conn(|c| Ok(c.query_row("PRAGMA busy_timeout", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(wait, 30_000);
    }
}
