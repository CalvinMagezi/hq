//! Whether Google still takes the sign-ins in the Lockbox, for HQ's look at itself
//! (`kept::running`). Each is asked about a few times a day: a pass is made and thrown away, and
//! nothing in the account is read. The Lockbox's record says each time.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::Result;
use hq_lockbox::{Access, Lockbox, Who};

use super::sign_in;

/// How long a clear answer stands.
const ASK_AGAIN: Duration = Duration::from_secs(6 * 60 * 60);
/// When there was no clear answer (no network, Google busy).
const TRY_AGAIN: Duration = Duration::from_secs(60 * 60);
const WHAT: &str = "check that the sign-in still works";

#[derive(Clone, Copy)]
struct Seen {
    /// The item as it was when asked: signing in again is asked about at once.
    of: i64,
    next: Instant,
    ended: Option<bool>,
}

/// What was last learned, by item name.
#[derive(Default)]
pub struct Checks(Mutex<BTreeMap<String, Seen>>);

impl Checks {
    /// The names of the sign-ins Google has ended. A failed ask keeps the last clear answer.
    pub async fn ended(&self, lockbox: &Lockbox) -> Vec<String> {
        self.look(lockbox, |opened| async move {
            sign_in::try_sign_in(&opened).await
        })
        .await
    }

    async fn look<F, Fut>(&self, lockbox: &Lockbox, ask: F) -> Vec<String>
    where
        F: Fn(hq_lockbox::Opened) -> Fut,
        Fut: Future<Output = Result<()>>,
    {
        let mut out = Vec::new();
        for meta in lockbox.list() {
            if !meta.on || !sign_in::is_google(&meta) {
                continue;
            }
            let last = self.seen().get(&meta.name).copied();
            let last = last.filter(|s| s.of == meta.updated_at);
            let ended = match last {
                Some(seen) if seen.next > Instant::now() => seen.ended,
                _ => {
                    let Ok(opened) = lockbox.open(&meta.name, &Who::Hq, Access::Read, WHAT) else {
                        continue;
                    };
                    let (ended, wait) = match ask(opened).await {
                        Ok(()) => (Some(false), ASK_AGAIN),
                        Err(e) if sign_in::sign_in_is_dead(&e) => (Some(true), ASK_AGAIN),
                        Err(_) => (last.and_then(|s| s.ended), TRY_AGAIN),
                    };
                    let seen = Seen {
                        of: meta.updated_at,
                        next: Instant::now() + wait,
                        ended,
                    };
                    self.seen().insert(meta.name.clone(), seen);
                    ended
                }
            };
            if ended == Some(true) {
                out.push(meta.name);
            }
        }
        out
    }

    fn seen(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Seen>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use hq_lockbox::{FileKey, Kind, NewItem, Secret, SendAs};

    use super::*;

    fn put(lockbox: &Lockbox, name: &str, replace: bool) {
        let item = NewItem {
            name: name.into(),
            label: "Google".into(),
            kind: Kind::SignIn,
            origins: vec!["oauth2.googleapis.com".into()],
            send_as: SendAs::Bearer,
            on: true,
        };
        let secret = Secret::new()
            .with("refresh_token", "made-up".to_string())
            .unwrap();
        lockbox.put(&item, &secret, replace).unwrap();
    }

    #[tokio::test]
    async fn an_ended_sign_in_is_named_and_not_asked_about_again_at_once() {
        let tmp = tempfile::tempdir().unwrap();
        let lockbox = Lockbox::new(
            tmp.path().join("lockbox"),
            Arc::new(FileKey(tmp.path().join("key"))),
        );
        put(&lockbox, "google", false);
        let checks = Checks::default();
        let asked = AtomicUsize::new(0);
        let dead = |_| async {
            asked.fetch_add(1, Ordering::Relaxed);
            Err(sign_in::Refused("invalid_grant".into()).into())
        };
        assert_eq!(checks.look(&lockbox, dead).await, ["google"]);
        assert_eq!(checks.look(&lockbox, dead).await, ["google"]);
        assert_eq!(asked.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn no_network_says_nothing_about_a_sign_in() {
        let tmp = tempfile::tempdir().unwrap();
        let lockbox = Lockbox::new(
            tmp.path().join("lockbox"),
            Arc::new(FileKey(tmp.path().join("key"))),
        );
        put(&lockbox, "google", false);
        let checks = Checks::default();
        let offline = |_| async { Err(anyhow::anyhow!("Google could not be reached")) };
        assert!(checks.look(&lockbox, offline).await.is_empty());
    }
}
