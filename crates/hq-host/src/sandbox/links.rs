//! Paths and the links on the way to them, as the sandbox's rules see them.

use std::path::{Path, PathBuf};

/// Whether the directories above `path` are themselves real, with no symlink on
/// the way (the last component may still be a link).
pub(super) fn parent_is_real(path: &Path) -> bool {
    path.parent()
        .is_none_or(|dir| dir.canonicalize().is_ok_and(|real| real == dir))
}

/// Whether `path` goes through a symlink that lies in one of `places`. A folder an agent was given
/// is named by its real path, so a link there was put in since, and leads where the agent chose.
pub(super) fn through_a_link_in(path: &Path, places: &[PathBuf]) -> bool {
    path.ancestors().any(|at| {
        at.is_symlink()
            && at
                .parent()
                .and_then(|dir| dir.canonicalize().ok())
                .is_some_and(|dir| places.iter().any(|p| dir.starts_with(p)))
    })
}

/// The paths, and for any that is a symlink where it leads: Seatbelt judges the
/// resolved path, so a rule on a dotfile linked into a dotfiles repo has to name
/// the repo's copy too.
pub(super) fn with_link_targets(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for path in paths {
        if let Ok(real) = path.canonicalize()
            && real != path
        {
            out.push(real);
        }
        out.push(path);
    }
    out.sort();
    out.dedup();
    out
}

/// The directories above each protected path, up to but not including HOME (or
/// the filesystem root): moving one would carry the path out from under the rule
/// that names it.
pub(super) fn pinned_parents<'a>(
    protected: impl Iterator<Item = &'a Path>,
    home: &Path,
) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = protected
        .flat_map(|p| {
            p.ancestors()
                .skip(1)
                .take_while(|a| *a != home && a.parent().is_some())
                .map(Path::to_path_buf)
        })
        .collect();
    out.sort();
    out.dedup();
    out
}
