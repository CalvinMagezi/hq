//! Bring a config that no longer loads back from the last copy that did, so one bad write cannot
//! keep HQ from starting. A phone has no other way to repair the file.

use std::path::{Path, PathBuf};

use figment::{Figment, providers::Serialized};

use super::{HqConfig, config_yaml};
use crate::fs_private::write_private;

pub(super) const LAST_GOOD: &str = "yaml.bak-last-good";
const BROKEN: &str = "yaml.bak-broken";
/// Written by a model pick before it replaces the file; the only copy on installs without a last good one.
const BEFORE_MODEL_PICK: &str = "yaml.bak-model-switch";

/// What a restore did, for the caller to tell the owner.
#[derive(Debug)]
pub struct Recovery {
    pub restored_from: PathBuf,
    pub broken_copy: PathBuf,
    pub error: String,
}

/// If the config at `path` loads, remember it as the last good copy. If it does not, replace it
/// with the newest remembered copy that does, keeping the broken file beside it. With no usable
/// copy the file is left alone and the caller's own load reports the error.
pub fn recover_config(path: &Path) -> anyhow::Result<Option<Recovery>> {
    let Ok(current) = std::fs::read(path) else {
        return Ok(None);
    };
    let last_good = path.with_extension(LAST_GOOD);
    let error = match file_error(&current) {
        None => {
            if std::fs::read(&last_good).ok().as_ref() != Some(&current) {
                write_private(&last_good, &current)?;
            }
            return Ok(None);
        }
        Some(e) => e,
    };
    let usable = [last_good, path.with_extension(BEFORE_MODEL_PICK)]
        .into_iter()
        .filter(|copy| std::fs::read(copy).is_ok_and(|text| file_error(&text).is_none()))
        .max_by_key(|copy| copy.metadata().and_then(|m| m.modified()).ok());
    let Some(restored_from) = usable else {
        return Ok(None);
    };
    let broken_copy = path.with_extension(BROKEN);
    write_private(&broken_copy, &current)?;
    write_private(path, std::fs::read(&restored_from)?)?;
    Ok(Some(Recovery {
        restored_from,
        broken_copy,
        error,
    }))
}

/// Why the file itself cannot be loaded. `HQ_` variables are left out: a bad one must not get a
/// sound file replaced.
pub(super) fn file_error(bytes: &[u8]) -> Option<String> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Some("the file is not UTF-8 text".into());
    };
    Figment::from(Serialized::defaults(HqConfig::default()))
        .merge(config_yaml(text))
        .extract::<HqConfig>()
        .err()
        .map(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "default_model: a\n";
    /// The shape an old model pick left behind: orphaned list items after the new list.
    const BAD: &str = "backends:\n  fallbacks:\n    - a\n  - b\n  backends: []\n";

    fn config(text: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, text).unwrap();
        (dir, path)
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn a_good_config_is_remembered_and_comes_back_when_it_breaks() {
        let (_dir, path) = config(GOOD);
        assert!(recover_config(&path).unwrap().is_none());
        std::fs::write(&path, BAD).unwrap();
        let done = recover_config(&path).unwrap().unwrap();
        assert_eq!(read(&path), GOOD);
        assert_eq!(read(&done.broken_copy), BAD);
    }

    #[test]
    fn the_copy_a_model_pick_made_is_used_when_nothing_else_was_remembered() {
        let (_dir, path) = config(BAD);
        std::fs::write(path.with_extension(BEFORE_MODEL_PICK), GOOD).unwrap();
        assert!(recover_config(&path).unwrap().is_some());
        assert_eq!(read(&path), GOOD);
    }

    #[test]
    fn with_no_usable_copy_the_broken_file_is_left_alone() {
        let (_dir, path) = config(BAD);
        std::fs::write(path.with_extension(LAST_GOOD), BAD).unwrap();
        assert!(recover_config(&path).unwrap().is_none());
        assert_eq!(read(&path), BAD);
    }
}
