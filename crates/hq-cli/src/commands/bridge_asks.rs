//! Hearing about a request file at once, without looking at it all day.
//!
//! HQ asks the bridge process for something (another device's facts, a phone's apps) by writing a
//! small file beside the config. Looking at both files on a timer cost about two wakes a second, day
//! and night, on a phone. Here the system says when a file in that folder changed. Where it cannot
//! (no watch left, an odd file system), the files are looked at on a timer as before.

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::watch;

/// A file is made first and filled a moment later: how long to wait before reading it.
const SETTLE: Duration = Duration::from_millis(50);
/// How often a watched file is looked at anyway, in case a change went unsaid.
const FALLBACK: Duration = Duration::from_secs(60);

/// Waits for one request file to change.
pub(super) struct Asks {
    /// `None` when the folder could not be watched. Dropping it ends the watch.
    watcher: Option<RecommendedWatcher>,
    told: watch::Receiver<()>,
    poll: Duration,
}

impl Asks {
    /// Watches `file`, or looks at it every `poll` when its folder cannot be watched.
    pub(super) fn new(file: &Path, poll: Duration) -> Self {
        let (tell, told) = watch::channel(());
        let watcher = watch_file(file.to_path_buf(), tell)
            .inspect_err(|e| tracing::debug!("request file not watched, looking instead: {e}"))
            .ok();
        Self {
            watcher,
            told,
            poll,
        }
    }

    /// Returns when the file may have changed, or after `at_most`. The caller looks at the file
    /// either way: this only says when it is worth looking.
    pub(super) async fn wait(&mut self, at_most: Duration) {
        if self.watcher.is_none() {
            return tokio::time::sleep(self.poll.min(at_most)).await;
        }
        let longest = FALLBACK.min(at_most);
        match tokio::time::timeout(longest, self.told.changed()).await {
            Ok(Ok(())) => {
                tokio::time::sleep(SETTLE).await;
                self.told.mark_unchanged();
            }
            // The watcher's thread ended: from here on the file is looked at on the timer.
            Ok(Err(_)) => self.watcher = None,
            Err(_) => {}
        }
    }
}

fn watch_file(file: PathBuf, tell: watch::Sender<()>) -> notify::Result<RecommendedWatcher> {
    let folder = file.parent().unwrap_or(Path::new(".")).to_path_buf();
    // By name only: the system may name the folder by another path than the one asked for.
    let name = file.file_name().map(|n| n.to_os_string());
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let ours = match &event {
            // Reading the file is an event too on Linux, and must not wake the reader again.
            Ok(e) => {
                !e.kind.is_access() && e.paths.iter().any(|p| p.file_name() == name.as_deref())
            }
            // Events were lost: look.
            Err(_) => true,
        };
        if ours {
            tell.send_replace(());
        }
    })?;
    watcher.watch(&folder, RecursiveMode::NonRecursive)?;
    Ok(watcher)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const LONG: Duration = Duration::from_secs(30);

    #[tokio::test]
    async fn a_written_request_is_heard_of_at_once_and_complete() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ask.want");
        let mut asks = Asks::new(&file, LONG);
        assert!(asks.watcher.is_some());
        let start = Instant::now();
        let to = file.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            std::fs::write(to, "phone\trecent\t1").unwrap();
        });
        asks.wait(LONG).await;
        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "phone\trecent\t1");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn reading_the_file_or_writing_another_wakes_nobody() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ask.want");
        std::fs::write(&file, "old").unwrap();
        let mut asks = Asks::new(&file, LONG);
        std::fs::read_to_string(&file).unwrap();
        std::fs::write(dir.path().join("other"), "x").unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!asks.told.has_changed().unwrap());
        let start = Instant::now();
        asks.wait(Duration::from_millis(200)).await;
        assert!(start.elapsed() >= Duration::from_millis(200));
    }

    #[tokio::test]
    async fn a_folder_that_cannot_be_watched_is_looked_at_on_the_timer() {
        let mut asks = Asks::new(
            Path::new("/no/such/folder/ask.want"),
            Duration::from_millis(20),
        );
        assert!(asks.watcher.is_none());
        let start = Instant::now();
        asks.wait(LONG).await;
        assert!(start.elapsed() < Duration::from_secs(10));
    }
}
