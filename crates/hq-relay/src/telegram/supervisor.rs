//! Keeps the Telegram relay alive and honest.
//!
//! `run_telegram_relay` used to start the bot once. If the dispatcher ended, or the token was
//! refused, nothing restarted it and the status file still said "connected". Now it runs the
//! bot in a loop: each pass first proves the token works (`getMe`), writes `connected` only
//! after that, and keeps proving it every minute. When a pass ends or a proof fails, the status
//! says why, the bot is restarted after a growing wait, and the owner's inbox gets one item if
//! it stays down more than a few minutes.

use anyhow::Result;
use hq_db::Database;
use hq_vault::VaultClient;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use teloxide::prelude::*;
use teloxide::{ApiError, RequestError};
use tracing::{info, warn};

use crate::relay_common::write_relay_status_fresh;
use crate::relay_health::{
    CONNECTED_FRESH_SECS, ERROR_FRESH_SECS, HEARTBEAT_SECS, Outage, redact, restart_delay,
};

/// Inbox source for the "relay is down" notice.
pub const TELEGRAM_RELAY_SOURCE: &str = "telegram-relay";
/// A pass that ran this long before failing was working: the next wait starts over at the first.
const HEALTHY_RUN: Duration = Duration::from_secs(120);
/// How long one `getMe` may take before it counts as a failure.
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

/// Why a `getMe` did not succeed.
pub(super) struct ProbeFailure {
    pub reason: String,
    /// The token itself was refused, which no amount of waiting fixes.
    pub token_rejected: bool,
}

/// The words for a failed Telegram request, with the token removed.
pub(super) fn explain(error: &RequestError, token: &str) -> ProbeFailure {
    match error {
        RequestError::Api(ApiError::InvalidToken) => ProbeFailure {
            reason: "Telegram rejected the bot token. Paste a fresh one in Settings, Chat apps."
                .into(),
            token_rejected: true,
        },
        RequestError::Network(_) => ProbeFailure {
            reason: format!(
                "could not reach Telegram ({})",
                redact(&error.to_string(), token)
            ),
            token_rejected: false,
        },
        other => ProbeFailure {
            reason: redact(&other.to_string(), token),
            token_rejected: false,
        },
    }
}

/// Asks Telegram who the bot is: the one call that proves the token and the network both work.
pub(super) async fn probe(bot: &Bot, token: &str) -> Result<(), ProbeFailure> {
    match tokio::time::timeout(PROBE_TIMEOUT, bot.get_me()).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(explain(&e, token)),
        Err(_) => Err(ProbeFailure {
            reason: "Telegram did not answer within 20 seconds".into(),
            token_rejected: false,
        }),
    }
}

/// What the relay is known to be doing, written where the chat apps card and `hq doctor` read it,
/// plus the one-notice-per-outage rule.
pub(super) struct Standing {
    vault_path: PathBuf,
    db: Arc<Database>,
    token: String,
    outage: Mutex<Outage>,
}

impl Standing {
    pub(super) fn new(vault_path: PathBuf, db: Arc<Database>, token: &str) -> Self {
        Self {
            vault_path,
            db,
            token: token.to_string(),
            outage: Mutex::new(Outage::default()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Outage> {
        self.outage.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The bot answered: write `connected` with a fresh heartbeat, and withdraw a down notice.
    pub(super) fn up(&self) {
        write_relay_status_fresh(
            &self.vault_path,
            "telegram",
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
            let key = down_key(since);
            let result = self.db.with_conn(|c| {
                hq_db::value_items::dismiss_open_by_dedup_on(c, TELEGRAM_RELAY_SOURCE, &key)
            });
            if let Err(e) = result {
                warn!(error = %e, "telegram: could not withdraw the relay-down notice");
            }
            info!("telegram: relay is back");
        }
    }

    /// The bot is not working: write why, and tell the owner once if it stays that way.
    pub(super) fn down(&self, reason: &str) {
        let reason = redact(reason, &self.token);
        write_relay_status_fresh(
            &self.vault_path,
            "telegram",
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
        let minutes = ((now - since) / 60).max(1);
        let item = hq_core::types::ValueItem::new(
            TELEGRAM_RELAY_SOURCE,
            hq_core::types::ValueKind::ActionNeeded,
            "Telegram is not answering",
            format!(
                "The Telegram relay has been down for about {minutes} minutes: {reason} \
                 Messages sent to the bot are not answered until it is back. HQ keeps retrying \
                 and withdraws this notice when it connects."
            ),
        )
        .with_dedup_key(down_key(since))
        .owner_only(true);
        if let Err(e) = hq_db::value_items::emit(&self.db, &item) {
            warn!(error = %e, "telegram: could not post the relay-down notice");
        }
    }
}

fn down_key(since: i64) -> String {
    format!("telegram-relay-down-{since}")
}

/// Runs the Telegram relay for as long as HQ runs, restarting it with a growing wait whenever
/// it ends or fails. Returns only if the relay cannot be started at all.
pub async fn run_telegram_relay(
    token: &str,
    vault: Arc<VaultClient>,
    db: Arc<Database>,
    thread_events: Option<tokio::sync::broadcast::Sender<String>>,
) -> Result<()> {
    let standing = Arc::new(Standing::new(
        vault.vault_path().to_path_buf(),
        db.clone(),
        token,
    ));
    let mut failures: u32 = 0;
    loop {
        let started = Instant::now();
        let pass = {
            let (token, vault, db, events, standing) = (
                token.to_string(),
                vault.clone(),
                db.clone(),
                thread_events.clone(),
                standing.clone(),
            );
            // Its own task, so a panic inside the bot is a failure here and not the end of this loop.
            tokio::spawn(hq_panics::guarded_task(async move {
                super::session::run_once(&token, vault, db, events, standing).await
            }))
            .await
        };
        let reason = match pass {
            Ok(Ok(())) => "the Telegram relay stopped".to_string(),
            Ok(Err(e)) => format!("{e:#}"),
            Err(join) if join.is_panic() => "the Telegram relay crashed".to_string(),
            Err(join) => format!("the Telegram relay task ended: {join}"),
        };
        failures = if started.elapsed() >= HEALTHY_RUN {
            1
        } else {
            failures.saturating_add(1)
        };
        let wait = restart_delay(failures);
        warn!(
            reason = %redact(&reason, token),
            retry_in_secs = wait.as_secs(),
            "telegram: relay is down, restarting"
        );
        standing.down(&reason);
        tokio::time::sleep(wait).await;
    }
}

/// The heartbeat: proves the token every minute and keeps the status file current. Transient
/// failures are written as `error` and it keeps going; it returns, with the reason, only when the
/// token is refused, which ends the run so the supervisor starts over.
pub(super) async fn heartbeat(bot: Bot, token: String, standing: Arc<Standing>) -> String {
    loop {
        tokio::time::sleep(Duration::from_secs(HEARTBEAT_SECS)).await;
        match probe(&bot, &token).await {
            Ok(()) => standing.up(),
            Err(f) if f.token_rejected => return f.reason,
            Err(f) => standing.down(&f.reason),
        }
    }
}

/// Aborts the tasks it holds when dropped, so a restarted relay does not leave the last one's
/// mailbox poller and watch scheduler running beside the new ones.
#[derive(Default)]
pub(super) struct TaskGuard(Vec<tokio::task::JoinHandle<()>>);

impl TaskGuard {
    pub(super) fn add(&mut self, handle: tokio::task::JoinHandle<()>) {
        self.0.push(handle);
    }

    pub(super) fn extend(&mut self, handles: Vec<tokio::task::JoinHandle<()>>) {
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

    fn standing() -> (tempfile::TempDir, Arc<Database>, Standing) {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open(&dir.path().join("vault.db")).unwrap());
        let s = Standing::new(dir.path().to_path_buf(), db.clone(), "123:secret");
        (dir, db, s)
    }

    fn status(dir: &std::path::Path) -> crate::relay_health::RelayStatus {
        crate::relay_health::read_relay_status(dir, "telegram").unwrap()
    }

    #[test]
    fn a_refused_token_is_named_as_one() {
        let f = explain(&RequestError::Api(ApiError::InvalidToken), "123:secret");
        assert!(f.token_rejected);
        assert!(f.reason.contains("Settings"));
    }

    #[test]
    fn other_failures_are_retryable_and_never_quote_the_token() {
        let f = explain(
            &RequestError::RetryAfter(teloxide::types::Seconds::from_seconds(3)),
            "123:secret",
        );
        assert!(!f.token_rejected);
        assert!(!f.reason.contains("123:secret"));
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
                [TELEGRAM_RELAY_SOURCE],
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
