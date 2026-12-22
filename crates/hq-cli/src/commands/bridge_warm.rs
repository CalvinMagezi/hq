//! The warm copy: while this phone shows another phone's HQ, it keeps the newest encrypted backup
//! of that HQ, so it can become the hub with the notes it has seen (`docs/plans/hub-follow-and-failover.md`,
//! slice 6). One command, `warm_pull`: fetch the hub's newest backup through the port that
//! `follow_request` opened, using the sign-in the hub handed over, keep the newest two, and say
//! what is held. With `fresh`, the hub is first asked to make a newer copy (`POST /backup/fresh`;
//! it decides whether it can spare one). The app asks on its own rhythm (every 15 minutes on Wi-Fi
//! or a charger, `fresh` only on Wi-Fi, and once at a switch); nothing here runs by itself.
//!
//! The file stays sealed. It is not opened here, because the backup words live in the app's
//! Keystore, not in this process; a copy that fails to open is found when it is restored, and the
//! one before it is still there.

use super::Control;
use crate::commands::backup_pull::{
    Auth, CONNECT_TIMEOUT, download, ensure_private_dir, latest, set_written,
};
use anyhow::{Context, Result, bail};
use hq_core::config::HqConfig;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// How many copies are kept: the newest and the one before it.
pub(super) const KEEP: usize = 2;
/// Between two asks while the hub is making a copy, and how many are made before the newest
/// copy already there is taken instead. A big vault takes a phone a minute or two.
const MAKING_PAUSE: Duration = Duration::from_secs(15);
const MAKING_ASKS: usize = 16;

/// What a pull found.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Fetched {
    pub name: String,
    pub size: u64,
    pub modified: u64,
    /// False when the copy was already held.
    pub new: bool,
}

/// Where the copies are kept: beside `config.yaml`, never inside the vault, so a restore of one
/// copy cannot erase the others.
pub(super) fn warm_dir() -> PathBuf {
    HqConfig::config_file_path().with_file_name("warm")
}

/// Asks the hub to make a newer copy and waits while it does. Returns the hub's reason when it
/// makes none. A hub without this route, or an ask that fails, is no reason: the pull that follows
/// takes whatever the hub has and reports its own trouble.
pub(super) async fn ask_fresh(base: &str, token: &str, pause: Duration) -> Option<String> {
    let http = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(Duration::from_secs(30))
        .build()
        .ok()?;
    for _ in 0..MAKING_ASKS {
        let res = http
            .post(format!("{base}/backup/fresh"))
            .bearer_auth(token)
            .send()
            .await
            .ok()?;
        if !res.status().is_success() {
            return None;
        }
        let body: Value = res.json().await.ok()?;
        match body["state"].as_str() {
            Some("making") => tokio::time::sleep(pause).await,
            Some("held") => return body["why"].as_str().map(str::to_string),
            _ => return None,
        }
    }
    None
}

/// Pulls the hub's newest backup from `base` (`http://127.0.0.1:<port>`) into `dir`.
pub(super) async fn fetch_newest(
    base: &str,
    token: &str,
    dir: &Path,
    keep: usize,
) -> Result<Fetched> {
    ensure_private_dir(dir).with_context(|| format!("cannot make {}", dir.display()))?;
    let http = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .build()?;
    let auth = Auth::Bearer(token);
    let newest = latest(&http, base, auth, "the hub").await?;
    if !hq_backup::is_backup_name(&newest.name) {
        bail!("the hub named a file that is not a backup: {}", newest.name);
    }
    let target = dir.join(&newest.name);
    if let Ok(meta) = std::fs::metadata(&target)
        && meta.len() == newest.size
    {
        return Ok(Fetched {
            name: newest.name,
            size: newest.size,
            modified: newest.modified,
            new: false,
        });
    }
    let partial = dir.join(format!(".{}.partial", newest.name));
    download(&http, base, auth, &newest, &partial).await?;
    set_written(&partial, newest.modified);
    std::fs::rename(&partial, &target)
        .with_context(|| format!("could not put {} in place", target.display()))?;
    let _ = hq_backup::prune(dir, keep, Some(&target));
    hq_backup::sweep_partials(dir);
    Ok(Fetched {
        name: newest.name,
        size: newest.size,
        modified: newest.modified,
        new: true,
    })
}

impl Control {
    /// Fetches the hub's newest backup while this phone shows its HQ. Says plainly when there is
    /// nothing to fetch from yet. It runs beside the command loop, which a copy being made would
    /// otherwise hold for minutes. A plain pull (the one a move of HQ waits for) replaces a pull
    /// already running; a `fresh` one gives way to it.
    pub(super) async fn warm_pull(self: &Arc<Self>, fresh: bool) {
        let grant = self.slots.lock().unwrap().grant.clone();
        let Some((port, token)) = grant else {
            return self
                .fail("warm_pull", "this phone is not showing another HQ")
                .await;
        };
        let mut slots = self.slots.lock().unwrap();
        if let Some(running) = &slots.warm {
            if fresh && !running.is_finished() {
                return;
            }
            running.abort();
        }
        let control = Arc::downgrade(self);
        slots.warm = Some(tokio::spawn(async move {
            let base = format!("http://127.0.0.1:{port}");
            let held = if fresh {
                ask_fresh(&base, &token, MAKING_PAUSE).await
            } else {
                None
            };
            let pulled = fetch_newest(&base, &token, &warm_dir(), KEEP).await;
            let Some(c) = control.upgrade() else { return };
            match pulled {
                Ok(f) => {
                    let mut event = json!({
                        "event": "warm_copy", "name": f.name, "size": f.size,
                        "modified": f.modified, "new": f.new,
                    });
                    if let Some(why) = held {
                        event["held"] = why.into();
                    }
                    c.emit(event).await
                }
                Err(e) => c.fail("warm_pull", format!("{e:#}")).await,
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const NAME: &str = "hq-backup-20261221T080000Z.hqbak";

    async fn hub(token: &str, body: &[u8]) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/backup/latest"))
            .and(header("authorization", format!("Bearer {token}").as_str()))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "name": NAME, "size": body.len(), "modified": 1_000,
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/backup/file/{NAME}")))
            .and(header("authorization", format!("Bearer {token}").as_str()))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body.to_vec()))
            .mount(&server)
            .await;
        server
    }

    #[tokio::test]
    async fn the_newest_backup_is_kept_once_and_found_again_without_a_second_download() {
        let server = hub("tok", b"sealed bytes").await;
        let dir = tempfile::tempdir().unwrap();
        let first = fetch_newest(&server.uri(), "tok", dir.path(), KEEP)
            .await
            .unwrap();
        assert!(first.new);
        assert_eq!(
            std::fs::read(dir.path().join(NAME)).unwrap(),
            b"sealed bytes"
        );
        let again = fetch_newest(&server.uri(), "tok", dir.path(), KEEP)
            .await
            .unwrap();
        assert!(!again.new);
        assert_eq!(again.name, NAME);
    }

    #[tokio::test]
    async fn a_fresh_copy_is_waited_for_and_a_refusal_says_why() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/backup/fresh"))
            .and(header("authorization", "Bearer tok"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"state": "making"})))
            .up_to_n_times(2)
            .expect(2)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/backup/fresh"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"state": "held", "why": "mobile_data"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let why = ask_fresh(&server.uri(), "tok", Duration::from_millis(1)).await;
        assert_eq!(why.as_deref(), Some("mobile_data"));
    }

    #[tokio::test]
    async fn a_hub_without_the_route_is_no_reason_to_stop() {
        let server = MockServer::start().await;
        assert_eq!(
            ask_fresh(&server.uri(), "tok", Duration::from_millis(1)).await,
            None
        );
    }

    #[tokio::test]
    async fn a_wrong_sign_in_leaves_nothing_behind() {
        let server = hub("tok", b"sealed bytes").await;
        let dir = tempfile::tempdir().unwrap();
        let err = fetch_newest(&server.uri(), "other", dir.path(), KEEP)
            .await
            .unwrap_err();
        assert!(!format!("{err:#}").is_empty());
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert!(left.is_empty(), "nothing is kept from a refused ask");
    }

    #[tokio::test]
    async fn only_the_two_newest_copies_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        for stamp in ["20261221T060000Z", "20261221T070000Z"] {
            let p = dir.path().join(format!("hq-backup-{stamp}.hqbak"));
            std::fs::write(&p, b"old").unwrap();
            let when = std::time::UNIX_EPOCH
                + std::time::Duration::from_secs(if stamp.contains("06") { 10 } else { 20 });
            std::fs::OpenOptions::new()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(when)
                .unwrap();
        }
        let server = hub("tok", b"newest").await;
        fetch_newest(&server.uri(), "tok", dir.path(), KEEP)
            .await
            .unwrap();
        let mut names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.iter().any(|n| n == NAME));
    }
}
