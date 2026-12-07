//! Whether there is a backup worth having: none set up, none written yet, or the newest too old.
//! Read only: it looks at the folder and the last recorded run, runs no backup and opens no file,
//! so `hq doctor`, the weekly digest and the "what needs you now" strip can all ask it freely.

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::{newest, status};

const DAY_SECS: u64 = 24 * 60 * 60;
/// A backup older than this is stale. Two days leaves a daily schedule room to miss one run.
pub const STALE_AFTER: Duration = Duration::from_secs(2 * DAY_SECS);

/// The file a hub touches in the backup folder each time a paired computer asks for the newest
/// backup (`hq backup pull`, which asks even when it has nothing new to copy). Its time is when
/// a computer last came for the copies.
pub const PULL_MARKER: &str = ".last-pulled";
/// A computer that has not come for the copies in this long, while newer backups exist, has
/// stopped. Three days leaves an hourly job room to miss a weekend with the Mac shut.
pub const PULL_STALE_AFTER: Duration = Duration::from_secs(3 * DAY_SECS);

/// Records that a computer just asked for the newest backup.
pub fn note_pull(dir: &Path) -> std::io::Result<()> {
    std::fs::write(dir.join(PULL_MARKER), b"")
}

/// How long it has been since a computer last pulled, when it has stopped: some computer has
/// pulled before, more than [`PULL_STALE_AFTER`] ago, and a backup newer than that pull exists.
/// `None` when no computer ever pulled (nobody asked for this), when the last pull is recent, or
/// when there is nothing new to have missed.
pub fn pull_gap(dir: &Path, now: SystemTime) -> Option<Duration> {
    let pulled = std::fs::metadata(dir.join(PULL_MARKER))
        .and_then(|m| m.modified())
        .ok()?;
    let (_, written) = newest(dir).ok().flatten()?;
    let age = now.duration_since(pulled).unwrap_or(Duration::ZERO);
    (age > PULL_STALE_AFTER && written > pulled).then_some(age)
}

/// What a look at the backup folder found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Health {
    /// No folder is named and no backup has been made: nothing protects the vault.
    NotSetUp,
    /// Backups are on, or a folder is named, but no backup is in it. `failed` is true when the
    /// last scheduled run recorded a failure.
    NoneYet { failed: bool },
    /// The newest backup is recent enough.
    Fresh { age: Duration },
    /// The newest backup is older than [`STALE_AFTER`].
    Stale { age: Duration, failed: bool },
    /// The folder could not be read.
    Unreadable(String),
}

/// Looks at `dir` (`backup.dir`, if one is set) as of `now`. `enabled` is `backup.enabled`.
pub fn assess(enabled: bool, dir: Option<&Path>, now: SystemTime) -> Health {
    let Some(dir) = dir else {
        return Health::NotSetUp;
    };
    let failed = status::read(dir).is_some_and(|s| !s.ok);
    // A folder that is not there yet holds no backup. The daemon makes it with its first one.
    let found = if dir.is_dir() { newest(dir) } else { Ok(None) };
    match found {
        Err(e) => Health::Unreadable(e.to_string()),
        // A folder someone named by hand with nothing in it and no schedule is no plan.
        Ok(None) if !enabled => Health::NotSetUp,
        Ok(None) => Health::NoneYet { failed },
        Ok(Some((_, written))) => {
            // A file dated ahead of the clock counts as just written.
            let age = now.duration_since(written).unwrap_or(Duration::ZERO);
            if age > STALE_AFTER {
                Health::Stale { age, failed }
            } else {
                Health::Fresh { age }
            }
        }
    }
}

impl Health {
    /// True when there is nothing to tell the owner.
    pub fn is_fine(&self) -> bool {
        matches!(self, Health::Fresh { .. })
    }

    fn days(age: Duration) -> u64 {
        age.as_secs() / DAY_SECS
    }

    /// One sentence for a report: what is wrong, or `None` when all is well.
    pub fn problem(&self) -> Option<String> {
        const FAILED: &str = " The last scheduled run failed; `hq backup status` says why.";
        match self {
            Health::Fresh { .. } => None,
            Health::NotSetUp => Some(
                "No backup is set up. If this machine is lost, so is everything HQ holds there. \
                 `hq backup keygen` and the `backup:` block in the config start one \
                 (docs/BACKUP.md)."
                    .to_string(),
            ),
            Health::NoneYet { failed } => Some(format!(
                "Backups are switched on but none has been written yet.{}",
                if *failed { FAILED } else { "" }
            )),
            Health::Stale { age, failed } => {
                let days = Self::days(*age);
                Some(format!(
                    "The last backup was {days} days ago.{}",
                    if *failed { FAILED } else { "" }
                ))
            }
            Health::Unreadable(why) => Some(format!("The backup folder cannot be read: {why}.")),
        }
    }

    /// A few words for a pill (at most 40 characters), or `None` when all is well.
    pub fn short(&self) -> Option<String> {
        match self {
            Health::Fresh { .. } => None,
            Health::NotSetUp => Some("No backup is set up".to_string()),
            Health::NoneYet { .. } => Some("No backup written yet".to_string()),
            Health::Stale { age, .. } => Some(format!("Last backup {} days ago", Self::days(*age))),
            Health::Unreadable(_) => Some("Backup folder unreadable".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const DAY: Duration = Duration::from_secs(DAY_SECS);

    fn backup_file(dir: &Path, name: &str) {
        fs::write(dir.join(name), b"x").unwrap();
    }

    fn failed_run(dir: &Path) {
        status::write(
            dir,
            &status::Status {
                finished: "2026-12-01T00:00:00+00:00".into(),
                ok: false,
                message: "the backup key file cannot be used".into(),
                path: None,
                files: 0,
                left_out: 0,
            },
        )
        .unwrap();
    }

    #[test]
    fn no_folder_means_no_backup_is_set_up() {
        let h = assess(false, None, SystemTime::now());
        assert_eq!(h, Health::NotSetUp);
        assert!(h.problem().unwrap().starts_with("No backup is set up"));
        assert_eq!(h.short().unwrap(), "No backup is set up");
        assert_eq!(assess(true, None, SystemTime::now()), Health::NotSetUp);
    }

    #[test]
    fn an_empty_folder_is_no_plan_unless_backups_are_on() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            assess(false, Some(dir.path()), SystemTime::now()),
            Health::NotSetUp
        );
        let on = assess(true, Some(dir.path()), SystemTime::now());
        assert_eq!(on, Health::NoneYet { failed: false });
        assert!(on.problem().unwrap().contains("none has been written yet"));
        // A folder the daemon has not made yet is the same as an empty one.
        let missing = dir.path().join("later");
        assert_eq!(
            assess(true, Some(&missing), SystemTime::now()),
            Health::NoneYet { failed: false }
        );
        assert_eq!(
            assess(false, Some(&missing), SystemTime::now()),
            Health::NotSetUp
        );
    }

    #[test]
    fn a_failed_run_is_named_when_there_is_nothing_to_show_for_it() {
        let dir = tempfile::tempdir().unwrap();
        failed_run(dir.path());
        let h = assess(true, Some(dir.path()), SystemTime::now());
        assert_eq!(h, Health::NoneYet { failed: true });
        assert!(h.problem().unwrap().contains("hq backup status"));
    }

    #[test]
    fn a_recent_backup_is_fine_and_says_nothing() {
        let dir = tempfile::tempdir().unwrap();
        backup_file(dir.path(), "hq-backup-20261203T060000Z.hqbak");
        let h = assess(true, Some(dir.path()), SystemTime::now());
        assert!(h.is_fine(), "{h:?}");
        assert!(h.problem().is_none() && h.short().is_none());
        // A folder with a backup counts even when the schedule is off: it was made by hand.
        assert!(assess(false, Some(dir.path()), SystemTime::now()).is_fine());
    }

    #[test]
    fn a_backup_is_stale_after_two_days_and_the_age_is_in_whole_days() {
        let dir = tempfile::tempdir().unwrap();
        backup_file(dir.path(), "hq-backup-20261203T060000Z.hqbak");
        let written = fs::metadata(dir.path().join("hq-backup-20261203T060000Z.hqbak"))
            .unwrap()
            .modified()
            .unwrap();
        let at = |later: Duration| assess(true, Some(dir.path()), written + later);
        assert!(at(2 * DAY).is_fine(), "exactly two days is not yet stale");
        let five = at(5 * DAY + Duration::from_secs(3600));
        assert!(matches!(five, Health::Stale { failed: false, .. }));
        assert_eq!(five.problem().unwrap(), "The last backup was 5 days ago.");
        assert_eq!(five.short().unwrap(), "Last backup 5 days ago");
        failed_run(dir.path());
        assert!(at(3 * DAY).problem().unwrap().contains("hq backup status"));
    }

    #[test]
    fn a_computer_that_stopped_pulling_is_noticed_and_one_that_never_pulled_is_not() {
        let dir = tempfile::tempdir().unwrap();
        backup_file(dir.path(), "hq-backup-20261203T060000Z.hqbak");
        let now = SystemTime::now();
        assert_eq!(pull_gap(dir.path(), now), None, "no computer ever pulled");

        note_pull(dir.path()).unwrap();
        let pulled = fs::metadata(dir.path().join(PULL_MARKER))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(
            pull_gap(dir.path(), pulled + 2 * DAY),
            None,
            "a recent pull"
        );

        // A backup written after the last pull, three days on: the pull has stopped.
        let newer = dir.path().join("hq-backup-20261204T060000Z.hqbak");
        backup_file(dir.path(), "hq-backup-20261204T060000Z.hqbak");
        fs::File::options()
            .write(true)
            .open(&newer)
            .unwrap()
            .set_modified(pulled + DAY)
            .unwrap();
        let gap = pull_gap(dir.path(), pulled + 4 * DAY).unwrap();
        assert_eq!(gap.as_secs() / DAY_SECS, 4);
    }

    #[test]
    fn nothing_new_since_the_last_pull_is_not_a_gap() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hq-backup-20261203T060000Z.hqbak");
        fs::write(&file, b"x").unwrap();
        note_pull(dir.path()).unwrap();
        let pulled = fs::metadata(dir.path().join(PULL_MARKER))
            .unwrap()
            .modified()
            .unwrap();
        // The newest backup is older than the last pull: the computer has everything.
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(pulled - DAY)
            .unwrap();
        assert_eq!(pull_gap(dir.path(), pulled + 30 * DAY), None);
    }

    #[test]
    fn a_file_dated_ahead_of_the_clock_counts_as_just_written() {
        let dir = tempfile::tempdir().unwrap();
        backup_file(dir.path(), "hq-backup-20261203T060000Z.hqbak");
        let written = fs::metadata(dir.path().join("hq-backup-20261203T060000Z.hqbak"))
            .unwrap()
            .modified()
            .unwrap();
        assert!(assess(true, Some(dir.path()), written - DAY).is_fine());
    }

    #[test]
    fn other_files_in_the_folder_are_not_backups() {
        let dir = tempfile::tempdir().unwrap();
        backup_file(dir.path(), "notes.txt");
        backup_file(dir.path(), "hq-backup-20261203T060000Z.hqbak.partial");
        assert_eq!(
            assess(true, Some(dir.path()), SystemTime::now()),
            Health::NoneYet { failed: false }
        );
    }

    #[test]
    fn a_path_that_is_not_a_folder_holds_no_backup() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("not-a-folder");
        fs::write(&file, b"x").unwrap();
        // Not a folder, so it holds no backup; the daemon's own check says why it cannot use it.
        assert_eq!(
            assess(true, Some(&file), SystemTime::now()),
            Health::NoneYet { failed: false }
        );
    }
}
