//! Which vault folders a picture may never be read from.
//!
//! A note's text names the pictures it embeds, and a model can write that text. So a picture is
//! refused when its real path lies in a private folder or a dot folder at any depth. The path is
//! checked after symlinks are resolved, so `./`, `//`, `..`, an absolute path or a link all end up
//! judged by where the file really is. `_media` and `_attachments` stay open: they hold pictures.
//!
//! The folder names repeat `hq_vault::rel_path::PRIVATE_FOLDERS` plus `_trash`, the one list. This
//! crate sits below `hq-vault` (it has no HQ dependency, and `hq-export` reaches it only through
//! here), so it keeps a copy rather than pulling the vault crate under every converter; a test in
//! `hq-suite-adapter` (`the_picture_guard_and_the_vault_agree_on_the_private_folders`) fails when
//! the two differ in either direction.

use std::path::{Component, Path};

/// A test in `hq-suite-adapter` fails if this misses a folder `hq-vault` keeps private.
pub const PRIVATE_FOLDERS: &[&str] = &["_system", "_threads", "_data", "_trash"];

/// Fold a name the way a case-insensitive volume compares it.
fn fold(name: &str) -> String {
    name.to_lowercase()
        .replace('\u{17f}', "s")
        .trim_end_matches(['.', ' '])
        .to_string()
}

/// Whether a directory name is one no read may enter: a private folder or a dot folder.
pub fn private_dir_name(name: &str) -> bool {
    name.starts_with('.') || PRIVATE_FOLDERS.contains(&fold(name).as_str())
}

/// Whether `real` (canonical) may be read (picture, brand asset or exported note) from the vault at `root` (canonical).
/// Anything not under `root` is refused as well.
pub fn readable_in_vault(root: &Path, real: &Path) -> bool {
    let Ok(rel) = real.strip_prefix(root) else {
        return false;
    };
    let mut parts = rel.components();
    // The file name itself may be a dot file, so only the folders above it are judged.
    let _file = parts.next_back();
    parts.all(|c| match c {
        Component::Normal(n) => !private_dir_name(&n.to_string_lossy()),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_judged_at_any_depth_and_any_case() {
        let r = Path::new("/v");
        for ok in [
            "/v/a.png",
            "/v/_media/cas/a.png",
            "/v/Notebooks/_attachments/a.png",
            "/v/n/.a.png",
        ] {
            assert!(readable_in_vault(r, Path::new(ok)), "{ok}");
        }
        for no in [
            "/v/_data/a.png",
            "/v/_System/a.png",
            "/v/x/_trash/a.png",
            "/v/.git/a.png",
            "/v/x/.y/a.png",
            "/other/a.png",
        ] {
            assert!(!readable_in_vault(r, Path::new(no)), "{no}");
        }
    }
}
