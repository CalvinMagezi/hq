//! The warm copy: while this phone shows another phone's HQ, it keeps the newest encrypted backup
//! of that HQ, so it can become the hub with the notes it has seen (`docs/plans/hub-follow-and-failover.md`,
//! slice 6). One command, `warm_pull`: fetch the hub's newest backup through the port that
//! `follow_request` opened, using the sign-in the hub handed over, keep the newest two, and say
//! what is held. The app asks on its own rhythm (every 15 minutes on Wi-Fi or a charger, and once
//! at a switch); nothing here runs by itself.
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
use serde_json::json;
use std::path::{Path, PathBuf};

/// How many copies are kept: the newest and the one before it.
pub(super) const KEEP: usize = 2;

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
    /// nothing to fetch from yet.
    pub(super) async fn warm_pull(&self) {
        let grant = self.slots.lock().unwrap().grant.clone();
        let Some((port, token)) = grant else {
            return self
                .fail("warm_pull", "this phone is not showing another HQ")
                .await;
        };
        let base = format!("http://127.0.0.1:{port}");
        match fetch_newest(&base, &token, &warm_dir(), KEEP).await {
            Ok(f) => {
                self.emit(json!({
                    "event": "warm_copy", "name": f.name, "size": f.size,
                    "modified": f.modified, "new": f.new,
                }))
                .await
            }
            Err(e) => self.fail("warm_pull", format!("{e:#}")).await,
        }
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
