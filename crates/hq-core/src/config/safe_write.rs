//! The one way `config.yaml` is written. A writer hands over the full new text; this refuses text
//! the loader would reject, replaces the file in one atomic step, and keeps the copies a person or
//! the start-up recovery (`recovery.rs`) can go back to. A bad edit can then fail, but it can no
//! longer leave a file HQ cannot start from, which a phone has no way to repair.

use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use anyhow::{Context, bail};

use super::recovery::{LAST_GOOD, file_error};
use crate::fs_lock::{LOCK_WAIT, lock_exclusive};
use crate::fs_private::{create_private_dir_all, write_private, write_private_atomic};

/// Held while a change to the config is read, made and written.
pub struct ConfigLock {
    // Declared first: the file lock goes before the in-process one, so another thread that gets
    // the mutex does not find the file still locked by this one.
    _file: Option<File>,
    _guard: MutexGuard<'static, ()>,
}

/// The config's text now, to change and write back, and the lock that keeps every other writer
/// out until it is dropped, in this process and the others. Without it two writers (a model pick
/// and a settings card) each start from the old text and the last one drops the other's change.
///
/// A missing file is empty text. One that is there but cannot be read is an error: treating it as
/// empty would replace every setting with the one being changed.
///
/// Drop the lock before calling another writer; it is not re-entrant.
pub fn open_for_edit(path: &Path) -> anyhow::Result<(String, ConfigLock)> {
    static WRITER: Mutex<()> = Mutex::new(());
    let guard = WRITER.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        create_private_dir_all(parent)?;
    }
    let lock = ConfigLock {
        _file: lock_exclusive(&path.with_extension("yaml.lock"), LOCK_WAIT),
        _guard: guard,
    };
    Ok((read_config_text(path)?.unwrap_or_default(), lock))
}

/// The config's text, `None` when there is no file, and an error when it cannot be read.
pub(super) fn read_config_text(path: &Path) -> anyhow::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// The file as it was before the most recent write that changed it.
const PREVIOUS: &str = "yaml.bak-prev";

/// Replaces the config at `path` with `text`.
///
/// 1. `text` must load as an `HqConfig` file layer, else nothing is touched.
/// 2. The old file, if it loads and differs, is kept as `config.yaml.bak-prev`.
/// 3. The new text is written to a temp file beside `path`, read back and checked again, then
///    renamed over `path`. An interrupted write leaves the old file whole.
/// 4. The new file is remembered as `config.yaml.bak-last-good`, so the restore at start-up
///    (`recovery.rs`) has nothing to lose. A failure of this copy never fails the write.
///
/// Where the directory cannot take a new file (a server config the service user may edit but not
/// replace), step 3 falls back to writing in place, still after the check in step 1.
pub fn write_config_text(path: &Path, text: &str) -> anyhow::Result<()> {
    if let Some(why) = file_error(text.as_bytes()) {
        bail!(
            "the new config would not load ({why}); {} was left as it was",
            path.display()
        );
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        create_private_dir_all(parent)?;
    }
    keep_previous(path, text);
    let reject = |bytes: &[u8]| match file_error(bytes) {
        Some(why) => Err(io::Error::new(io::ErrorKind::InvalidData, why)),
        None => Ok(()),
    };
    match write_private_atomic(path, text, reject) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            write_private(path, text).with_context(|| format!("writing {}", path.display()))?
        }
        Err(e) => return Err(e).with_context(|| format!("writing {}", path.display())),
    }
    if let Err(e) = write_private(&path.with_extension(LAST_GOOD), text) {
        tracing::warn!(
            "could not remember {} as the last good config: {e}",
            path.display()
        );
    }
    Ok(())
}

/// Copies the current file to `bak-prev` when it loads and `new_text` changes it. A file that
/// does not load is not worth keeping over a copy that does.
fn keep_previous(path: &Path, new_text: &str) {
    let Ok(current) = std::fs::read(path) else {
        return;
    };
    if current == new_text.as_bytes() || file_error(&current).is_some() {
        return;
    }
    if let Err(e) = write_private(&path.with_extension(PREVIOUS), &current) {
        tracing::warn!(
            "could not keep a copy of {} before writing: {e}",
            path.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::HqConfig;
    use super::*;

    fn setup(text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, text).unwrap();
        (dir, path)
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn writers_at_the_same_time_all_keep_their_change() {
        let (_dir, path) = setup("default_model: a\n");
        let keys = ["web_search_peer", "task_peer", "user_name", "searxng_url"];
        std::thread::scope(|s| {
            for key in keys {
                let path = &path;
                s.spawn(move || {
                    let (text, _held) = open_for_edit(path).unwrap();
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    write_config_text(path, &format!("{text}{key}: x\n")).unwrap();
                });
            }
        });
        let text = read(&path);
        for key in keys {
            assert!(text.contains(key), "{key} was lost:\n{text}");
        }
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_taken_for_an_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        assert_eq!(open_for_edit(&path).unwrap().0, "");
        let bytes = b"default_model: \xff\n";
        std::fs::write(&path, bytes).unwrap();
        assert!(open_for_edit(&path).is_err());
        let err = HqConfig::save_patch_to_path(&path, |c| c.default_model = "b".into());
        assert!(err.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        let err = HqConfig::load_from_path(&path).unwrap_err().to_string();
        assert!(err.contains("cannot read"), "{err}");
    }

    #[test]
    fn a_write_replaces_the_file_and_keeps_the_old_one() {
        let (_dir, path) = setup("default_model: a\n");
        write_config_text(&path, "default_model: b\n").unwrap();
        assert_eq!(read(&path), "default_model: b\n");
        assert_eq!(read(&path.with_extension(PREVIOUS)), "default_model: a\n");
        assert_eq!(read(&path.with_extension(LAST_GOOD)), "default_model: b\n");
    }

    #[test]
    fn text_that_would_not_load_is_refused_and_nothing_changes() {
        let (_dir, path) = setup("default_model: a\n");
        let bad = "backends:\n  fallbacks:\n    - a\n  - b\n";
        let err = write_config_text(&path, bad).unwrap_err().to_string();
        assert!(err.contains("would not load"), "{err}");
        assert_eq!(read(&path), "default_model: a\n");
        assert!(!path.with_extension(PREVIOUS).exists());
        assert!(!path.with_extension(LAST_GOOD).exists());
    }

    #[test]
    fn a_broken_file_never_replaces_the_good_backup() {
        let (_dir, path) = setup("default_model: good\n");
        write_config_text(&path, "default_model: good2\n").unwrap();
        // Something outside HQ breaks the file, then a writer repairs it.
        std::fs::write(&path, "backends:\n  fallbacks:\n    - a\n  - b\n").unwrap();
        write_config_text(&path, "default_model: fixed\n").unwrap();
        assert_eq!(
            read(&path.with_extension(PREVIOUS)),
            "default_model: good\n"
        );
        assert_eq!(read(&path), "default_model: fixed\n");
    }

    #[test]
    fn writing_the_same_text_again_keeps_the_older_backup() {
        let (_dir, path) = setup("default_model: a\n");
        write_config_text(&path, "default_model: b\n").unwrap();
        write_config_text(&path, "default_model: b\n").unwrap();
        assert_eq!(read(&path.with_extension(PREVIOUS)), "default_model: a\n");
    }

    #[test]
    fn a_new_file_and_its_directory_are_created_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("config.yaml");
        write_config_text(&path, "default_model: a\n").unwrap();
        assert_eq!(read(&path), "default_model: a\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(path.parent().unwrap()), 0o700);
        }
    }

    #[test]
    fn no_temp_file_is_left_behind() {
        let (dir, path) = setup("default_model: a\n");
        write_config_text(&path, "default_model: b\n").unwrap();
        let _ = write_config_text(&path, "backends: [");
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().all(|n| !n.contains(".tmp-")), "{names:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_config_stays_a_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("dotfiles.yaml");
        std::fs::write(&real, "default_model: a\n").unwrap();
        let link = dir.path().join("config.yaml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_config_text(&link, "default_model: b\n").unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(read(&real), "default_model: b\n");
    }
}
