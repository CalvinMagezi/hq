//! Which Google sign-ins Google turned down when HQ last asked, for HQ's look at itself
//! (`kept::running`). Every use HQ makes of a sign-in writes here, and so does [`check`], which
//! asks a few times a day so that an ended one is found before it is needed (the owner's choice,
//! 2027-01-01).

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use hq_core::config::HqConfig;
use hq_lockbox::{Access, Lockbox, Meta, Opened, Who};

use super::sign_in;

const FILE: &str = "google-ended.json";
/// What the Lockbox's record of uses says about a check.
const WHAT: &str = "check that the sign-in still works";

/// Asks Google for a pass for each sign-in that is on, and throws it away: nothing in the account
/// is read. An ended sign-in is an answer, not a failure; `Err` is a check that got no answer.
pub async fn check(lockbox: &Lockbox) -> Result<()> {
    check_with(lockbox, |opened| async move {
        sign_in::try_sign_in(&opened).await
    })
    .await
}

async fn check_with<F, Fut>(lockbox: &Lockbox, ask: F) -> Result<()>
where
    F: Fn(Opened) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let mut unanswered = None;
    for meta in lockbox.list() {
        if !meta.on || !sign_in::is_google(&meta) {
            continue;
        }
        // A frozen Lockbox is the owner's doing, not a check that broke.
        let Ok(opened) = lockbox.open(&meta.name, &Who::Hq, Access::Read, WHAT) else {
            continue;
        };
        if let Err(e) = ask(opened).await
            && !sign_in::sign_in_is_dead(&e)
        {
            unanswered = Some(e);
        }
    }
    match unanswered {
        Some(e) => bail!("a Google sign-in could not be checked: {e}"),
        None => Ok(()),
    }
}

/// Item name to the item's `updated_at` when Google turned it down, so that signing in again
/// clears the mark by itself. A file, because HQ uses Google from more than one process.
pub struct Marks(PathBuf);

impl Marks {
    pub fn standard() -> Self {
        Self::at(&HqConfig::hq_dir())
    }

    pub fn at(dir: &Path) -> Self {
        Self(dir.join(FILE))
    }

    fn read(&self) -> BTreeMap<String, i64> {
        std::fs::read(&self.0)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Notes how Google just answered for a sign-in. Best effort: a use never fails over this.
    pub(super) fn note(&self, item: &Meta, ended: bool) {
        let mut marks = self.read();
        let changed = if ended {
            marks.insert(item.name.clone(), item.updated_at) != Some(item.updated_at)
        } else {
            marks.remove(&item.name).is_some()
        };
        if !changed {
            return;
        }
        let written = serde_json::to_vec(&marks)
            .map_err(std::io::Error::other)
            .and_then(|bytes| std::fs::write(&self.0, bytes));
        if let Err(e) = written {
            tracing::warn!(error = %e, "google: a sign-in's state was not kept");
        }
    }

    /// The names of the sign-ins that are on and that Google has ended.
    pub fn ended(&self, lockbox: &Lockbox) -> Vec<String> {
        let marks = self.read();
        lockbox
            .list()
            .into_iter()
            .filter(|m| m.on && sign_in::is_google(m))
            .filter(|m| marks.get(&m.name) == Some(&m.updated_at))
            .map(|m| m.name)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use hq_lockbox::{FileKey, Kind, NewItem, Secret, SendAs};

    use super::*;

    #[test]
    fn a_sign_in_google_turned_down_is_named_until_it_works_or_is_signed_in_again() {
        let tmp = tempfile::tempdir().unwrap();
        let lockbox = Lockbox::new(
            tmp.path().join("lockbox"),
            Arc::new(FileKey(tmp.path().join("key"))),
        );
        let item = NewItem {
            name: "google".into(),
            label: "Google".into(),
            kind: Kind::SignIn,
            origins: vec!["oauth2.googleapis.com".into()],
            send_as: SendAs::Bearer,
            on: true,
        };
        let secret = Secret::new()
            .with("refresh_token", "made-up".to_string())
            .unwrap();
        lockbox.put(&item, &secret, false).unwrap();
        let meta = lockbox.meta("google").unwrap();
        let marks = Marks::at(tmp.path());
        assert!(marks.ended(&lockbox).is_empty());

        marks.note(&meta, true);
        assert_eq!(marks.ended(&lockbox), ["google"]);
        marks.note(&meta, false);
        assert!(marks.ended(&lockbox).is_empty());

        // A mark made before the owner signed in again says nothing about the new sign-in.
        let older = Meta {
            updated_at: meta.updated_at - 1,
            ..meta
        };
        marks.note(&older, true);
        assert!(marks.ended(&lockbox).is_empty());
    }

    #[tokio::test]
    async fn a_check_asks_about_sign_ins_that_are_on_and_fails_only_without_an_answer() {
        let tmp = tempfile::tempdir().unwrap();
        let lockbox = Lockbox::new(
            tmp.path().join("lockbox"),
            Arc::new(FileKey(tmp.path().join("key"))),
        );
        for (name, on) in [("google", true), ("google-off", false)] {
            let item = NewItem {
                name: name.into(),
                label: "Google".into(),
                kind: Kind::SignIn,
                origins: vec!["oauth2.googleapis.com".into()],
                send_as: SendAs::Bearer,
                on,
            };
            let secret = Secret::new()
                .with("refresh_token", "made-up".to_string())
                .unwrap();
            lockbox.put(&item, &secret, false).unwrap();
        }
        let asked = AtomicUsize::new(0);
        let ended = |_| async {
            asked.fetch_add(1, Ordering::Relaxed);
            Err(sign_in::Refused("invalid_grant".into()).into())
        };
        check_with(&lockbox, ended).await.unwrap();
        assert_eq!(asked.load(Ordering::Relaxed), 1);
        let offline = |_| async { bail!("Google could not be reached") };
        assert!(check_with(&lockbox, offline).await.is_err());
    }
}
