//! When each daemon task last ran, kept across restarts so that a daily task stays daily however
//! often HQ is started.

use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tracing::{debug, warn};

/// State file location relative to vault root.
const STATE_FILE: &str = "_system/.daemon-task-state.json";

#[derive(Serialize, Deserialize, Default)]
pub struct TaskState {
    /// Task name -> last successful run time (UTC).
    pub last_run: HashMap<String, DateTime<Utc>>,
    /// When the daemon last started.
    pub last_startup: Option<DateTime<Utc>>,
    /// When the daemon last shut down cleanly.
    pub last_shutdown: Option<DateTime<Utc>>,
    /// The build and settings of the last start, as one opaque value.
    #[serde(default)]
    pub setup: Option<String>,
}

impl TaskState {
    /// Load persisted state from disk. Returns default if file doesn't exist or is corrupt.
    pub fn load(vault_path: &Path) -> Self {
        let path = Self::path(vault_path);
        match std::fs::read_to_string(&path) {
            Ok(contents) => serde_json::from_str(&contents).unwrap_or_else(|e| {
                warn!("daemon task state corrupt, starting fresh: {e}");
                Self::default()
            }),
            Err(_) => {
                debug!("no daemon task state found, starting fresh");
                Self::default()
            }
        }
    }

    /// Save state to disk (atomic: write to temp, then rename).
    pub fn save(&self, vault_path: &Path) -> Result<()> {
        let path = Self::path(vault_path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    /// Record a successful task run.
    pub fn mark_run(&mut self, task_name: &str) {
        self.last_run.insert(task_name.to_string(), Utc::now());
    }

    /// Record daemon startup.
    pub fn mark_startup(&mut self) {
        self.last_startup = Some(Utc::now());
    }

    /// Record clean daemon shutdown.
    pub fn mark_shutdown(&mut self) {
        self.last_shutdown = Some(Utc::now());
    }

    /// How long before `now` the task last ran. A run saved in the future (the clock was set back
    /// since) counts as just now, so it cannot hold a task off for longer than its interval.
    pub fn age(&self, task_name: &str, now: DateTime<Utc>) -> Option<Duration> {
        let last = *self.last_run.get(task_name)?;
        Some((now - last).to_std().unwrap_or_default())
    }

    fn path(vault_path: &Path) -> PathBuf {
        vault_path.join(STATE_FILE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_run_survives_a_restart_and_an_older_file_still_reads() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = TaskState::default();
        state.mark_run("daily");
        state.setup = Some("a".into());
        state.save(dir.path()).unwrap();
        let back = TaskState::load(dir.path());
        assert_eq!(back.last_run, state.last_run);
        assert_eq!(back.setup.as_deref(), Some("a"));

        let old = r#"{"last_run":{"daily":"2026-01-01T00:00:00Z"},"last_startup":null,"last_shutdown":null}"#;
        std::fs::write(TaskState::path(dir.path()), old).unwrap();
        let back = TaskState::load(dir.path());
        assert!(back.last_run.contains_key("daily") && back.setup.is_none());
    }

    #[test]
    fn a_run_in_the_future_is_just_now_and_an_unknown_task_has_no_age() {
        let now = Utc::now();
        let mut state = TaskState::default();
        let at = |secs| now + chrono::Duration::seconds(secs);
        state.last_run.insert("past".into(), at(-90));
        state.last_run.insert("future".into(), at(90));
        assert_eq!(state.age("past", now), Some(Duration::from_secs(90)));
        assert_eq!(state.age("future", now), Some(Duration::ZERO));
        assert_eq!(state.age("never", now), None);
    }
}
