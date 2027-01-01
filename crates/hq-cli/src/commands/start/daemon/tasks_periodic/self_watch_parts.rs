//! How the parts of HQ that are not scheduled jobs are doing, for `hq_tools::kept::running`: the
//! chat relays, the search watcher, the embedder, the backup, the sign-ins HQ works with and the
//! paired computers. The words stay the same while the trouble does.

use std::path::Path;
use std::sync::LazyLock;
use std::time::SystemTime;

use hq_core::config::HqConfig;
use hq_db::Database;
use hq_tools::kept::running::{Part, State};

fn part(name: impl Into<String>, state: State) -> Part {
    Part {
        name: name.into(),
        state,
    }
}

fn down(words: &str) -> State {
    State::Down(words.to_string())
}

fn relays(config: &HqConfig, vault_path: &Path, now: i64) -> Vec<Part> {
    use hq_relay::relay_health::{Health, assess, read_relay_status};
    if config.profile.is_lite() {
        return Vec::new();
    }
    let relay = &config.relay;
    [
        (
            "Telegram",
            "telegram",
            "telegram relay",
            relay.telegram_enabled && relay.telegram_token.is_some(),
        ),
        (
            "Discord",
            "discord",
            "discord relay",
            relay.discord_enabled && relay.discord_token.is_some(),
        ),
    ]
    .into_iter()
    .filter(|(.., on)| *on)
    .map(|(service, platform, name, _)| {
        let state = match assess(read_relay_status(vault_path, platform).as_ref(), now) {
            Health::Up { .. } => State::Working,
            _ => down(&format!(
                "The {service} relay is not answering, so messages to the bot get no reply."
            )),
        };
        part(name, state)
    })
    .collect()
}

fn search(config: &HqConfig, vault_path: &Path) -> Vec<Part> {
    use hq_daemon::vault_watch::{WatchState, status};
    let mut parts = Vec::new();
    if config.vault_watch.enabled
        && let Some(report) = status::read(vault_path)
    {
        let state = match report.state {
            WatchState::Watching | WatchState::Polling => State::Working,
            WatchState::CatchingUp => {
                down("Search is still catching up on the notes, so it may miss recent ones.")
            }
            WatchState::NotWatching => down(
                "Search is not following note edits as they happen. It catches up every 30 \
                 minutes.",
            ),
        };
        parts.push(part("search watcher", state));
    }
    if config.embeds_notes()
        && let Some(worker) = hq_daemon::embedding_worker::read(vault_path)
    {
        let state = if worker.backoff_secs > 0 {
            down("Search by meaning is falling behind: indexing notes for it keeps failing.")
        } else {
            State::Working
        };
        parts.push(part("embeddings", state));
    }
    parts
}

fn backup(config: &HqConfig) -> Part {
    use hq_backup::health::{Health, assess};
    let health = assess(
        config.backup.enabled,
        config.backup.dir.as_deref(),
        SystemTime::now(),
    );
    let state = match health {
        Health::NotSetUp => State::NotSetUp("No backup is set up.".into()),
        Health::Fresh { .. } | Health::NoneYet { failed: false } => State::Working,
        Health::NoneYet { failed: true } => down("The backup has never succeeded."),
        Health::Stale { .. } => down("The newest backup is more than two days old."),
        Health::Unreadable(_) => down("The backup folder cannot be read."),
    };
    part("backup", state)
}

/// The providers that turn HQ's model calls away, as the record of those calls shows.
fn models(db: &Database, now: i64) -> Vec<Part> {
    let refused = hq_db::model_health::refused(db, now).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "self-watch: model calls not read");
        Vec::new()
    });
    refused
        .into_iter()
        .map(|provider| {
            let why = format!(
                "HQ's calls to the model provider \"{provider}\" are being refused: its sign-in \
                 or key needs a look, or the account is out of credit."
            );
            part(format!("model {provider}"), State::Down(why))
        })
        .collect()
}

static GOOGLE: LazyLock<hq_tools::google::alive::Checks> = LazyLock::new(Default::default);

/// The Google and GitHub sign-ins that have ended. Apart from [`look`]: asking Google takes the
/// network.
pub(super) async fn sign_ins() -> Vec<Part> {
    let mut parts = Vec::new();
    if let Ok(lockbox) = hq_lockbox::installed() {
        for item in GOOGLE.ended(&lockbox).await {
            let why =
                format!("Google ended the sign-in \"{item}\". Sign in again in Settings, Lockbox.");
            parts.push(part(format!("google sign-in {item}"), State::Down(why)));
        }
    }
    let github = hq_tools::github::app::Store::standard().load();
    if github.is_some_and(|record| record.needs_reconnect) {
        parts.push(part(
            "github sign-in",
            State::Down("GitHub ended HQ's sign-in. Sign in again in Settings, Lockbox.".into()),
        ));
    }
    parts
}

/// Every part this HQ is set up to have, as it stands now, the sign-ins aside.
pub(super) fn look(config: &HqConfig, vault_path: &Path, db: &Database, now: i64) -> Vec<Part> {
    let mut parts = relays(config, vault_path, now);
    parts.extend(search(config, vault_path));
    parts.extend(models(db, now));
    parts.push(backup(config));
    if config.profile.is_mobile() && hq_tools::agent_host::native_host_names().len() <= 1 {
        parts.push(part(
            "computers",
            State::NotSetUp(
                "No computer is paired, so HQ cannot run coding helpers or builds.".into(),
            ),
        ));
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relay_that_never_reported_is_down_and_a_missing_backup_is_only_not_set_up() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = HqConfig::default();
        config.relay.telegram_enabled = true;
        config.relay.telegram_token = Some("test-token".into());
        config.backup.enabled = false;
        config.backup.dir = None;
        let db = Database::open_memory().unwrap();
        let parts = look(&config, dir.path(), &db, 1_000);
        let of = |name: &str| {
            parts
                .iter()
                .find(|p| p.name == name)
                .map(|p| p.state.clone())
        };
        assert!(
            matches!(of("telegram relay"), Some(State::Down(_))),
            "{parts:?}"
        );
        assert!(
            matches!(of("backup"), Some(State::NotSetUp(_))),
            "{parts:?}"
        );
        assert_eq!(of("discord relay"), None, "not set up to run");
    }
}
