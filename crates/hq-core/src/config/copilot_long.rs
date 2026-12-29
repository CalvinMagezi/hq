//! Which Copilot models the owner has switched to their long context window.
//!
//! Copilot sells many models in two sizes: a default window and a longer one, which some models
//! price higher per token and which always sends more per turn. HQ keeps the default unless the
//! owner picks the long one, so the choice is a short list of model ids in its own file beside the
//! config, written without touching the owner's `config.yaml`.

use std::path::{Path, PathBuf};

/// The file holding the list, beside the config file.
pub const LONG_CONTEXT_FILE: &str = "copilot-long-context.json";

/// Where the list lives for the config this process reads.
pub fn long_context_path() -> PathBuf {
    super::HqConfig::config_file_path().with_file_name(LONG_CONTEXT_FILE)
}

/// The model ids on their long window; none when there is no file or it cannot be read.
pub fn read_long_context(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Whether the owner put `model` on its long window.
pub fn long_context_on(path: &Path, model: &str) -> bool {
    read_long_context(path)
        .iter()
        .any(|m| m.eq_ignore_ascii_case(model))
}

/// Put `model` on its long window, or back on the default one. `true` when that changed anything.
pub fn set_long_context(path: &Path, model: &str, on: bool) -> std::io::Result<bool> {
    let mut models = read_long_context(path);
    let had = models.iter().any(|m| m.eq_ignore_ascii_case(model));
    if had == on {
        return Ok(false);
    }
    if on {
        models.push(model.to_string());
    } else {
        models.retain(|m| !m.eq_ignore_ascii_case(model));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    crate::fs_private::write_private(&tmp, serde_json::to_string(&models)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_goes_on_and_off_and_a_missing_or_broken_file_means_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(LONG_CONTEXT_FILE);
        assert!(!long_context_on(&path, "alpha-1"));
        assert!(set_long_context(&path, "alpha-1", true).unwrap());
        assert!(!set_long_context(&path, "Alpha-1", true).unwrap());
        assert!(long_context_on(&path, "ALPHA-1"));
        assert!(!long_context_on(&path, "alpha-2"));
        assert!(set_long_context(&path, "alpha-1", false).unwrap());
        assert!(read_long_context(&path).is_empty());
        std::fs::write(&path, "{ not json").unwrap();
        assert!(read_long_context(&path).is_empty());
    }
}
