//! The files the owner's own git configuration includes.
//!
//! `~/.gitconfig` is readable inside the strict wall, but a line such as
//! `[includeIf "gitdir:~/work/"] path = ~/.gitconfig-work` points at a file that is not, and git
//! then stops with a permission error in every repository the condition matches. The host reads
//! the owner's two configuration files, which no agent can write, and opens read-only exactly the
//! files they name, one level of nesting deep. Nothing else under HOME opens with them.

use crate::sandbox::{HQ_HOME_DIR, SECRET_HOME_DIRS, SECRET_HOME_FILES};
use std::path::{Path, PathBuf};

/// Where git looks for the owner's configuration: the classic file and the XDG one.
const ROOTS: &[&str] = &[".gitconfig", ".config/git/config"];
/// Directories under HOME an include never opens, however it is spelled. A line in a git file
/// should not be a way to reach a login or HQ's own state.
const NEVER: &[&[&str]] = &[SECRET_HOME_DIRS, SECRET_HOME_FILES, &[HQ_HOME_DIR]];
/// A configuration file is small. A bigger one is not read, which also keeps a device or a huge
/// file from stalling a launch.
const MAX_BYTES: u64 = 256 * 1024;

/// The files included by the owner's git configuration, as paths that exist. Only paths inside
/// HOME are returned, and none of the locations in [`NEVER`].
pub(crate) fn included_files(home: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for root in ROOTS {
        for first in includes_of(&home.join(root), home) {
            // One level of nesting: what the included file includes is read too, no deeper.
            for second in includes_of(&first, home) {
                push_new(&mut found, second, home);
            }
            push_new(&mut found, first, home);
        }
    }
    found
}

fn push_new(found: &mut Vec<PathBuf>, path: PathBuf, home: &Path) {
    if allowed(&path, home) && !found.contains(&path) {
        found.push(path);
    }
}

/// Inside HOME, not under a protected location. Compared on canonical paths, so a symlink out of
/// HOME or into a login folder does not get through.
fn allowed(path: &Path, home: &Path) -> bool {
    let Ok(real) = path.canonicalize() else {
        return false;
    };
    let home = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    real.is_file()
        && real.starts_with(&home)
        && !NEVER
            .iter()
            .copied()
            .flatten()
            .any(|n| real.starts_with(home.join(n)))
}

fn includes_of(file: &Path, home: &Path) -> Vec<PathBuf> {
    let Ok(meta) = std::fs::metadata(file) else {
        return Vec::new();
    };
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Vec::new();
    }
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let base = file.parent().unwrap_or(home);
    let mut in_include = false;
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(header) = line.strip_prefix('[') {
            let name = header.split([']', ' ', '"']).next().unwrap_or("");
            in_include =
                name.eq_ignore_ascii_case("include") || name.eq_ignore_ascii_case("includeif");
            continue;
        }
        if !in_include {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("path") {
            continue;
        }
        let value = value.trim().trim_matches('"');
        let path = match value.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None => base.join(value),
        };
        out.push(path);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn a_file_the_gitconfig_includes_is_found_by_home_or_relative_path() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        write(
            &home.join(".gitconfig"),
            "[user]\n\tname = A\n[includeIf \"gitdir:~/work/\"]\n\tpath = ~/.gitconfig-work\n[include]\n\tpath = .gitconfig-local\n",
        );
        write(
            &home.join(".gitconfig-work"),
            "[user]\n\temail = a@example.com\n",
        );
        write(&home.join(".gitconfig-local"), "[core]\n");
        let found = included_files(home);
        let real = home.canonicalize().unwrap();
        assert!(found.contains(&real.join(".gitconfig-work")), "{found:?}");
        assert!(found.contains(&real.join(".gitconfig-local")), "{found:?}");
    }

    #[test]
    fn only_one_level_of_nesting_is_followed() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        write(&home.join(".gitconfig"), "[include]\n\tpath = ~/a\n");
        write(&home.join("a"), "[include]\n\tpath = ~/b\n");
        write(&home.join("b"), "[include]\n\tpath = ~/c\n");
        write(&home.join("c"), "[core]\n");
        let names: Vec<String> = included_files(home)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(names.contains(&"a".into()) && names.contains(&"b".into()));
        assert!(!names.contains(&"c".into()), "{names:?}");
    }

    #[test]
    fn a_path_line_outside_an_include_section_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        write(
            &home.join(".gitconfig"),
            "[core]\n\tpath = ~/notes\n[alias]\n\tpath = ~/notes\n",
        );
        write(&home.join("notes"), "private");
        assert!(included_files(home).is_empty());
    }

    #[test]
    fn logins_hq_and_files_outside_home_are_never_opened() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let elsewhere = dir.path().join("elsewhere");
        write(&home.join(".ssh/id_test"), "SECRET");
        write(&home.join(".hq/operator.token"), "SECRET");
        write(&home.join(".npmrc"), "SECRET");
        write(&elsewhere, "OUTSIDE");
        write(
            &home.join(".gitconfig"),
            &format!(
                "[include]\n\tpath = ~/.ssh/id_test\n\tpath = ~/.hq/operator.token\n\tpath = ~/.npmrc\n\tpath = {}\n",
                elsewhere.display()
            ),
        );
        assert!(included_files(&home).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_into_a_login_folder_does_not_get_through() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        write(&home.join(".ssh/config"), "SECRET");
        std::os::unix::fs::symlink(home.join(".ssh/config"), home.join(".gitconfig-work")).unwrap();
        write(
            &home.join(".gitconfig"),
            "[include]\n\tpath = ~/.gitconfig-work\n",
        );
        assert!(included_files(home).is_empty());
    }

    #[test]
    fn a_missing_gitconfig_or_a_missing_include_gives_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(included_files(dir.path()).is_empty());
        write(
            &dir.path().join(".gitconfig"),
            "[include]\n\tpath = ~/gone\n",
        );
        assert!(included_files(dir.path()).is_empty());
    }
}
