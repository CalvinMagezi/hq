//! Which vault notes may be handed to a helper: ordinary notes only, never HQ's own folders.

use anyhow::{Result, bail};

/// Only an ordinary note may reach a helper: a path inside the vault, outside HQ's own folders.
pub fn check_note(raw: &str) -> Result<()> {
    let path = hq_vault::rel_path::RelPath::parse(raw)?;
    let top = path.top().unwrap_or_default();
    if top.starts_with('_') || top.starts_with('.') {
        bail!("{raw} is not a note a helper may read");
    }
    Ok(())
}

/// The file of an ordinary note, checked again after links are followed: a link in a normal folder
/// can lead out of the vault or into HQ's own folders.
pub fn resolve_note(vault: &std::path::Path, raw: &str) -> Result<std::path::PathBuf> {
    check_note(raw)?;
    let root = vault.canonicalize()?;
    let target = vault.join(raw).canonicalize()?;
    let inside = target.strip_prefix(&root)?;
    check_note(&inside.to_string_lossy())?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_must_be_an_ordinary_path_in_the_vault() {
        assert!(check_note("Notebooks/plan.md").is_ok());
        for bad in [
            "../secret.md",
            "/etc/hosts",
            "_data/vault.db",
            ".git/config",
        ] {
            assert!(check_note(bad).is_err(), "{bad}");
        }
    }
}
