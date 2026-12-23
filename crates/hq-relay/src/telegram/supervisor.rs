//! The Telegram side of keeping its relay honest: `crate::relay_supervisor` restarts the bot, and
//! this proves the token works (`getMe`) before the status says `connected`, then every minute.

use anyhow::Result;
use hq_db::Database;
use hq_vault::VaultClient;
use std::sync::Arc;
use std::time::Duration;
use teloxide::prelude::*;
use teloxide::{ApiError, RequestError};

use crate::relay_health::{HEARTBEAT_SECS, redact};
use crate::relay_supervisor::{Relay, Standing, keep_running};

const TELEGRAM: Relay = Relay {
    key: "telegram",
    name: "Telegram",
    source: "telegram-relay",
};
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

/// Runs the Telegram relay for as long as HQ runs, restarting it with a growing wait whenever
/// it ends or fails.
pub async fn run_telegram_relay(
    token: &str,
    vault: Arc<VaultClient>,
    db: Arc<Database>,
    thread_events: Option<tokio::sync::broadcast::Sender<String>>,
) -> Result<()> {
    let vault_path = vault.vault_path().to_path_buf();
    let standing = Arc::new(Standing::new(TELEGRAM, vault_path, db.clone(), token));
    let (token, proves) = (token.to_string(), standing.clone());
    keep_running(standing, move || {
        let (token, vault, db, events, standing) = (
            token.clone(),
            vault.clone(),
            db.clone(),
            thread_events.clone(),
            proves.clone(),
        );
        async move { super::session::run_once(&token, vault, db, events, standing).await }
    })
    .await;
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
