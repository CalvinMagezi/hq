//! Keeps a chat relay alive and honest, whichever chat app it is for.
//!
//! A bot that is started once stays dead after it ends: a refused token, or a dispatcher that
//! stops, would leave that chat app silent until HQ itself is restarted. Here each run is one pass
//! of a loop: when it ends, the status file says why, the bot is started again after a
//! growing wait, and the owner's inbox gets one item if it stays down more than a few minutes.

use anyhow::Result;
use hq_db::Database;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing::{info, warn};

use crate::relay_common::write_relay_status;
use crate::relay_health::{CONNECTED_FRESH_SECS, ERROR_FRESH_SECS, Outage, redact, restart_delay};

/// A pass that ran this long before failing was working: the next wait starts over at the first.
const HEALTHY_RUN: Duration = Duration::from_secs(120);

/// Which chat app a relay is for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Relay {
    /// The name of its status file.
    pub key: &'static str,
    /// The name a person knows it by.
    pub name: &'static str,
    /// Inbox source for its "relay is down" notice.
    pub source: &'static str,
}

impl Relay {
    fn down_key(&self, since: i64) -> String {
        format!("{}-down-{since}", self.source)
    }
}

/// What the relay is known to be doing, written where the chat apps card and `hq doctor` read it,
/// plus the one-notice-per-outage rule.
pub(crate) struct Standing {
    relay: Relay,
    vault_path: PathBuf,
    db: Arc<Database>,
    token: String,
    outage: Mutex<Outage>,
}

impl Standing {
    pub(crate) fn new(relay: Relay, vault_path: PathBuf, db: Arc<Database>, token: &str) -> Self {
        Self {
            relay,
            vault_path,
            db,
            token: token.to_string(),
            outage: Mutex::new(Outage::default()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Outage> {
        self.outage.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The bot answers: write `connected` with a fresh heartbeat, and withdraw a down notice.
    pub(crate) fn up(&self) {
        write_relay_status(
            &self.vault_path,
            self.relay.key,
            "connected",
            Some("bot online"),
            None,
            Some(CONNECTED_FRESH_SECS),
        );
        let (since, told) = {
            let mut outage = self.lock();
            (outage.since(), outage.up())
        };
        if let (true, Some(since)) = (told, since) {
            let key = self.relay.down_key(since);
            let result = self.db.with_conn(|c| {
                hq_db::value_items::dismiss_open_by_dedup_on(c, self.relay.source, &key)
            });
            if let Err(e) = result {
                warn!(relay = self.relay.key, error = %e, "could not withdraw the relay-down notice");
            }
            info!(relay = self.relay.key, "relay is back");
        }
    }

    /// The bot is not working: write why, and tell the owner once if it stays that way.
    pub(crate) fn down(&self, reason: &str) {
        let reason = redact(reason, &self.token);
        write_relay_status(
            &self.vault_path,
            self.relay.key,
            "error",
            None,
            Some(&reason),
            Some(ERROR_FRESH_SECS),
        );
        let now = chrono::Utc::now().timestamp();
        let (announce, since) = {
            let mut outage = self.lock();
            (outage.down(now), outage.since().unwrap_or(now))
        };
        if announce {
            self.announce(&reason, since, now);
        }
    }

    fn announce(&self, reason: &str, since: i64, now: i64) {
        let name = self.relay.name;
        let minutes = ((now - since) / 60).max(1);
        let item = hq_core::types::ValueItem::new(
            self.relay.source,
            hq_core::types::ValueKind::ActionNeeded,
            format!("{name} is not answering"),
            format!(
                "The {name} relay has been down for about {minutes} minutes: {reason} \
                 Messages sent to the bot are not answered until it is back. HQ keeps retrying \
                 and withdraws this notice when it connects."
            ),
        )
        .with_dedup_key(self.relay.down_key(since))
        .owner_only(true);
        if let Err(e) = hq_db::value_items::emit(&self.db, &item) {
            warn!(relay = self.relay.key, error = %e, "could not post the relay-down notice");
        }
    }
}

/// Runs `pass` for as long as HQ runs, starting it again with a growing wait whenever it ends or
/// fails.
pub(crate) async fn keep_running<P, F>(standing: Arc<Standing>, pass: P)
where
    P: Fn() -> F,
    F: std::future::Future<Output = Result<()>> + Send + 'static,
{
    let name = standing.relay.name;
    let mut failures: u32 = 0;
    loop {
        let started = Instant::now();
        // Its own task, so a panic inside the bot is a failure here and not the end of this loop.
        let ended = tokio::spawn(hq_panics::guarded_task(pass())).await;
        let reason = match ended {
            Ok(Ok(())) => format!("the {name} relay stopped"),
            Ok(Err(e)) => format!("{e:#}"),
            Err(join) if join.is_panic() => format!("the {name} relay crashed"),
            Err(join) => format!("the {name} relay task ended: {join}"),
        };
        failures = if started.elapsed() >= HEALTHY_RUN {
            1
        } else {
            failures.saturating_add(1)
        };
        let wait = restart_delay(failures);
        warn!(
            relay = standing.relay.key,
            reason = %redact(&reason, &standing.token),
            retry_in_secs = wait.as_secs(),
            "relay is down, restarting"
        );
        standing.down(&reason);
        tokio::time::sleep(wait).await;
    }
}

/// Aborts the tasks it holds when dropped, so a restarted relay does not leave the last one's
/// mailbox poller and watch scheduler running beside the new ones.
#[derive(Default)]
pub(crate) struct TaskGuard(Vec<tokio::task::JoinHandle<()>>);

impl TaskGuard {
    pub(crate) fn add(&mut self, handle: tokio::task::JoinHandle<()>) {
        self.0.push(handle);
    }

    pub(crate) fn extend(&mut self, handles: Vec<tokio::task::JoinHandle<()>>) {
        self.0.extend(handles);
    }
}

impl Drop for TaskGuard {
    fn drop(&mut self) {
        for handle in &self.0 {
            handle.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST: Relay = Relay {
        key: "telegram",
        name: "Telegram",
        source: "telegram-relay",
    };

    fn standing() -> (tempfile::TempDir, Arc<Database>, Standing) {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open(&dir.path().join("vault.db")).unwrap());
        let s = Standing::new(TEST, dir.path().to_path_buf(), db.clone(), "123:secret");
        (dir, db, s)
    }

    fn status(dir: &std::path::Path) -> crate::relay_health::RelayStatus {
        crate::relay_health::read_relay_status(dir, TEST.key).unwrap()
    }

    #[test]
    fn up_and_down_write_what_is_true() {
        let (dir, _db, s) = standing();
        s.down("could not reach Telegram (url https://api.telegram.org/bot123:secret/getMe)");
        let st = status(dir.path());
        assert_eq!(st.status, "error");
        assert!(!st.error_message.unwrap().contains("123:secret"));
        assert_eq!(st.fresh_for_secs, Some(ERROR_FRESH_SECS));
        s.up();
        let st = status(dir.path());
        assert_eq!(st.status, "connected");
        assert_eq!(st.fresh_for_secs, Some(CONNECTED_FRESH_SECS));
        assert!(st.error_message.is_none());
    }

    fn open_notices(db: &Database) -> i64 {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM value_items WHERE source_task = ?1 \
                 AND state IN ('pending','routed','delivered')",
                [TEST.source],
                |r| r.get::<_, i64>(0),
            )?)
        })
        .unwrap()
    }

    #[test]
    fn a_long_outage_is_one_inbox_item_that_is_withdrawn_on_recovery() {
        let (_dir, db, s) = standing();
        // An outage that began ten minutes ago, as the supervisor would have recorded it.
        let long_ago = chrono::Utc::now().timestamp() - 600;
        assert!(!s.lock().down(long_ago), "the first failure is a blip");
        s.down("could not reach Telegram");
        s.down("could not reach Telegram");
        assert_eq!(open_notices(&db), 1, "once, however often it fails");
        s.up();
        assert_eq!(open_notices(&db), 0, "withdrawn when it connects");
    }

    #[test]
    fn a_short_outage_posts_nothing() {
        let (_dir, db, s) = standing();
        s.down("could not reach Telegram");
        s.up();
        assert_eq!(open_notices(&db), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_relay_that_cannot_start_is_tried_again() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let (dir, _db, s) = standing();
        let tries = Arc::new(AtomicU32::new(0));
        let counted = tries.clone();
        let running = tokio::spawn(keep_running(Arc::new(s), move || {
            let nth = counted.fetch_add(1, Ordering::SeqCst);
            async move {
                match nth {
                    0 => anyhow::bail!("no network yet (token 123:secret)"),
                    1 => panic!("the bot broke"),
                    _ => std::future::pending().await,
                }
            }
        }));
        while tries.load(Ordering::SeqCst) < 3 {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        assert_eq!(
            status(dir.path()).error_message.as_deref(),
            Some("the Telegram relay crashed")
        );
        running.abort();
    }

    #[tokio::test]
    async fn dropping_the_guard_stops_its_tasks() {
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let mut guard = TaskGuard::default();
        guard.add(tokio::spawn(async move {
            let _tx = tx;
            std::future::pending::<()>().await;
        }));
        drop(guard);
        // The task owned the sender; it was aborted, so the receiver sees it dropped.
        assert!(rx.await.is_err());
    }
}
