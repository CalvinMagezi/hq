//! One parse of `config.yaml` for every caller, redone only when something it reads changed.
//!
//! `HqConfig::load()` reads the file, parses the YAML, merges the environment and registers the
//! protected-file rules, and about 150 places called it, some of them several times per chat turn
//! or tool call. [`HqConfig::load_cached`] answers the same thing from a copy kept in memory. The
//! copy is thrown away when the file's modified time or size changes, when the path changes, or
//! when anything in the process environment changes (HQ settings and the provider keys a phone is
//! handed come from there). A file written in the last two seconds is never trusted from the
//! copy, because a second write in the same clock tick could leave the same time and size.
//!
//! Callers get an owned [`HqConfig`], as `load()` gives, so a change in one place never reaches
//! another through the copy.

use super::HqConfig;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

/// How recently a file must have been written for the copy to be passed over.
const RACY_WINDOW: Duration = Duration::from_secs(2);

struct Cached {
    path: PathBuf,
    stamp: Option<(SystemTime, u64)>,
    env: u64,
    config: HqConfig,
}

fn slot() -> &'static Mutex<Option<Cached>> {
    static SLOT: OnceLock<Mutex<Option<Cached>>> = OnceLock::new();
    SLOT.get_or_init(Default::default)
}

fn stamp_of(path: &std::path::Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn env_fingerprint() -> u64 {
    let mut vars: Vec<(std::ffi::OsString, std::ffi::OsString)> = std::env::vars_os().collect();
    vars.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    vars.hash(&mut h);
    h.finish()
}

impl HqConfig {
    /// [`HqConfig::load`], answered from a copy when the file and the environment are as they
    /// were. Use it wherever the config is read on a hot path (a chat turn, a tool call, a
    /// timer). A file that no longer parses gives the last good copy, so one bad save does not
    /// turn every tool call into an error; with no good copy yet it is the load error.
    pub fn load_cached() -> anyhow::Result<Self> {
        let path = Self::config_read_path();
        let stamp = stamp_of(&path);
        let env = env_fingerprint();
        let mut slot = slot().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = slot.as_ref()
            && c.path == path
            && c.stamp == stamp
            && c.env == env
            && !is_racy(stamp)
        {
            return Ok(c.config.clone());
        }
        match Self::load() {
            Ok(config) => {
                *slot = Some(Cached {
                    path,
                    stamp,
                    env,
                    config: config.clone(),
                });
                Ok(config)
            }
            Err(e) => match slot.as_ref().filter(|c| c.path == path) {
                Some(last_good) => {
                    tracing::warn!(error = %e, "config.yaml does not load, using the last good copy");
                    Ok(last_good.config.clone())
                }
                None => Err(e),
            },
        }
    }

    /// Drops the in-memory copy, so the next [`HqConfig::load_cached`] reads the file. For code
    /// that has just written the file and wants no doubt.
    pub fn forget_cached() {
        *slot().lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

fn is_racy(stamp: Option<(SystemTime, u64)>) -> bool {
    stamp.is_some_and(|(modified, _)| {
        SystemTime::now()
            .duration_since(modified)
            .map(|age| age < RACY_WINDOW)
            .unwrap_or(true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_in_the_future_or_just_written_is_racy() {
        assert!(is_racy(Some((SystemTime::now(), 1))));
        assert!(!is_racy(Some((
            SystemTime::now() - Duration::from_secs(60),
            1
        ))));
        assert!(!is_racy(None));
    }

    #[test]
    fn the_environment_changes_the_fingerprint() {
        let before = env_fingerprint();
        // SAFETY: a name nothing else reads; the test only needs the fingerprint to move.
        unsafe { std::env::set_var("HQ_TEST_LIVE_FINGERPRINT", "1") };
        let after = env_fingerprint();
        unsafe { std::env::remove_var("HQ_TEST_LIVE_FINGERPRINT") };
        assert_ne!(before, after);
    }
}
