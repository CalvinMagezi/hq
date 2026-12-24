//! What a command nobody approved could leave in a project for another program to act on.
//!
//! Such a command may change the project it runs in, because a restore point can bring that back
//! (`exec::Wall::Project`). Some names are more than a file, though: git reads its settings, and
//! runs programs they name, in any folder that holds a `.git`, and a coding agent does the same
//! with its settings and hooks. Those run later, with none of this command's walls. The ones that
//! are there are closed to it. One that is not there cannot be closed (bubblewrap has nothing to
//! mount), so the folder is looked through again when the command has ended, and a new one gets
//! another name, under which nothing finds it. Nothing is deleted: the owner can read it, and an
//! undo takes it away like any file the command made.
//!
//! A file with a second name outside the project is closed as well, since a write reaches both.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use hq_core::restore_point::{holds_orders, runs_later};

use crate::sandbox::Opening;

/// Most files and folders looked through before a command runs. After it there is no limit, or a
/// command could hide what it leaves behind a pile of files.
const MAX_ENTRIES: usize = 200_000;
/// Most places closed off for what this file finds.
const MAX_CLOSED: usize = 1_000;
/// What is added to a name.
const ASIDE: &str = ".set-aside-by-hq";

/// A name another program acts on, and where it points if it is a link.
type Place = (PathBuf, Option<PathBuf>);

/// The project as it was before the command.
pub(crate) struct Before {
    project: PathBuf,
    closed: HashSet<PathBuf>,
    places: HashSet<Place>,
}

#[derive(Default)]
struct Look {
    places: Vec<Place>,
    /// Folders with git's own files in them and no `.git` around them (a bare repository).
    bare: Vec<PathBuf>,
    /// Files with more than one name, by the file: how many names it has, and the ones here.
    names: HashMap<(u64, u64), (u64, Vec<PathBuf>)>,
    unread: Vec<PathBuf>,
}

fn is(name: &OsStr, other: &str) -> bool {
    name.to_string_lossy().eq_ignore_ascii_case(other)
}

fn acted_on(path: &Path, is_link: bool) -> bool {
    // A link under such a folder's name brings a whole folder of settings with it.
    runs_later(path) || (is_link && path.file_name().is_some_and(holds_orders))
}

/// Looks through `project` without following a link, and not into what is in `closed`.
/// `after` the command there is no limit, and a folder it shut is opened again.
fn look(project: &Path, closed: &HashSet<PathBuf>, after: bool) -> Result<Look, String> {
    let mut found = Look::default();
    let mut seen = 0usize;
    let mut todo = vec![project.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let listed = std::fs::read_dir(&dir).or_else(|_| {
            if after {
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
            }
            std::fs::read_dir(&dir)
        });
        let Ok(listed) = listed else {
            found.unread.push(dir);
            continue;
        };
        let mut git_files = [false; 3];
        for entry in listed.flatten() {
            seen += 1;
            if !after && seen > MAX_ENTRIES {
                return Err(format!(
                    "this folder holds more than {MAX_ENTRIES} files, too many to look through"
                ));
            }
            let path = entry.path();
            for (have, name) in git_files.iter_mut().zip(["HEAD", "objects", "refs"]) {
                *have |= is(&entry.file_name(), name);
            }
            let Ok(md) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let link = md.file_type().is_symlink();
            if !link && closed.contains(&path) {
                continue;
            }
            if acted_on(&path, link) {
                let to = link.then(|| std::fs::read_link(&path).unwrap_or_default());
                found.places.push((path.clone(), to));
            }
            if md.is_dir() {
                todo.push(path);
            } else if md.is_file() && md.nlink() > 1 {
                let file = found.names.entry((md.dev(), md.ino())).or_default();
                file.0 = md.nlink();
                file.1.push(path);
            }
        }
        if git_files == [true; 3] && dir != project {
            found.bare.push(dir);
        }
    }
    Ok(found)
}

/// What a command in `cwd` is closed off from there, and what is needed to see afterwards what it
/// left. An error says why it may not change that folder.
pub(crate) fn before(cwd: &Path) -> Result<(Opening, Before), String> {
    let project = cwd
        .canonicalize()
        .map_err(|e| format!("the folder cannot be read: {e}"))?;
    let kept = crate::restore::not_kept(&project)?;
    let mut closed: HashSet<PathBuf> = kept.into_iter().collect();
    let found = look(&project, &closed, false)?;
    let known = closed.len();
    for (path, to) in &found.places {
        // A link cannot be closed, what it points to can.
        let real = if to.is_some() {
            path.canonicalize().ok()
        } else {
            Some(path.clone())
        };
        closed.extend(real.filter(|p| p.starts_with(&project) && *p != project));
    }
    closed.extend(found.bare);
    closed.extend(found.unread);
    for (names, here) in found.names.into_values() {
        if here.len() as u64 != names {
            closed.extend(here);
        }
    }
    if closed.len() - known > MAX_CLOSED {
        return Err(format!(
            "more than {MAX_CLOSED} files in this folder are also linked from outside it, or are settings another program runs from"
        ));
    }
    let mut list: Vec<PathBuf> = closed.iter().cloned().collect();
    list.sort();
    let before = Before {
        project,
        closed,
        places: found.places.into_iter().collect(),
    };
    Ok((Opening { closed: list }, before))
}

impl Before {
    /// Gives another name to everything the command left that another program would act on, and
    /// says so, one line each.
    pub(crate) fn set_aside_new(&self) -> Vec<String> {
        let found = match look(&self.project, &self.closed, true) {
            Ok(found) => found,
            Err(why) => return vec![format!("HQ could not look through the folder: {why}\n")],
        };
        let mut new: Vec<PathBuf> = found
            .places
            .into_iter()
            .filter(|place| !self.places.contains(place))
            .map(|(path, _)| path)
            // Without its HEAD git does not take it for a repository.
            .chain(found.bare.iter().map(|dir| dir.join("HEAD")))
            .collect();
        // The innermost first, so the names of the others still hold.
        new.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
        new.dedup();
        let name = |p: &Path| {
            p.strip_prefix(&self.project)
                .unwrap_or(p)
                .display()
                .to_string()
        };
        let mut said: Vec<String> = new
            .iter()
            .map(|path| match set_aside(path) {
                Ok(to) => format!(
                    "HQ renamed {} to {}: another program would act on it later, and nobody approved this command.\n",
                    name(path),
                    to.to_string_lossy()
                ),
                Err(e) => format!(
                    "Warning: this command left {}, which another program may act on, and HQ could not rename it ({e}). Check it before working in this folder.\n",
                    name(path)
                ),
            })
            .collect();
        said.extend(found.unread.iter().map(|dir| {
            format!(
                "Warning: HQ could not look into {} after this command. Check it before working there.\n",
                name(dir)
            )
        }));
        said
    }
}

/// Gives `path` its new name and returns that.
fn set_aside(path: &Path) -> std::io::Result<OsString> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(std::io::ErrorKind::InvalidInput.into());
    };
    let free = (1..).find_map(|n| {
        let mut to = name.to_os_string();
        to.push(ASIDE);
        if n > 1 {
            to.push(format!("-{n}"));
        }
        std::fs::symlink_metadata(dir.join(&to))
            .is_err()
            .then_some(to)
    });
    let to = free.unwrap_or_default();
    std::fs::rename(path, dir.join(&to)).or_else(|_| {
        // The command may have closed the folder.
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        std::fs::rename(path, dir.join(&to))
    })?;
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git").arg("-C").arg(dir).args(args).output();
        assert!(out.unwrap().status.success(), "git {args:?}");
    }

    fn write(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// A project with an agent's settings in `app/`, and a folder beside it.
    fn project() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (project, beside) = (root.join("project"), root.join("beside"));
        write(project.join("src/a.txt"), "a\n");
        write(project.join("app/.claude/settings.json"), "{}");
        write(beside.join("out.txt"), "outside\n");
        git(&project, &["init", "-q"]);
        (tmp, project, beside)
    }

    #[test]
    fn what_another_program_would_act_on_gets_another_name() {
        let (_tmp, project, _) = project();
        let (_, before) = before(&project).unwrap();
        for file in [
            ".mcp.json",
            ".claude/settings.json",
            ".claude/hooks/x.sh",
            ".claude/agents/kept.md",
            ".cursor/hooks.json",
            ".codex/config.toml",
            "app/.claude/settings.local.json",
            "src/.git/config",
            "lib/.GIT/hooks/post-checkout",
            "bare/HEAD",
            "bare/objects/x",
            "bare/refs/x",
            "bare/config",
        ] {
            write(project.join(file), "x");
        }
        std::os::unix::fs::symlink("agents", project.join("app/.git")).unwrap();
        fs::create_dir_all(project.join("cfg")).unwrap();
        std::os::unix::fs::symlink("../cfg", project.join("src/.claude")).unwrap();
        let shut = project.join("shut");
        write(shut.join(".mcp.json"), "x");
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
        let said = before.set_aside_new();
        for file in [
            ".mcp.json",
            ".claude/settings.json",
            ".claude/hooks",
            "app/.claude/settings.local.json",
            ".cursor/hooks.json",
            ".codex/config.toml",
            "app/.git",
            "src/.git",
            "src/.claude",
            "lib/.GIT",
            "bare/HEAD",
            "shut/.mcp.json",
        ] {
            let at = project.join(file);
            assert!(fs::symlink_metadata(&at).is_err(), "{file}: {said:?}");
            let aside = format!("{}{ASIDE}", at.display());
            assert!(fs::symlink_metadata(aside).is_ok(), "{file}: {said:?}");
            assert!(said.iter().any(|l| l.contains(&format!("renamed {file} "))));
        }
        assert_eq!(said.len(), 12, "{said:?}");
        for file in [".claude/agents/kept.md", "app/.claude/settings.json"] {
            assert!(project.join(file).exists(), "{file}");
        }
        // A second time there is nothing left to do.
        assert!(before.set_aside_new().is_empty());
    }

    /// What the wall closes when it is there is what gets another name when it is new.
    #[test]
    fn the_names_are_the_ones_the_wall_closes() {
        for shape in crate::sandbox::PROJECT_READONLY {
            let path = Path::new("app").join(shape);
            assert!(path.ancestors().any(runs_later), "{shape}");
        }
        assert!(!runs_later(Path::new(".claude/worktrees/x/settings.json")));
    }

    #[test]
    fn a_name_already_taken_gets_a_number() {
        let (_tmp, project, _) = project();
        let (_, before) = before(&project).unwrap();
        write(project.join(format!(".mcp.json{ASIDE}")), "first");
        write(project.join(".mcp.json"), "second");
        before.set_aside_new();
        let read = |n: &str| fs::read_to_string(project.join(n)).unwrap();
        assert_eq!(read(&format!(".mcp.json{ASIDE}")), "first");
        assert_eq!(read(&format!(".mcp.json{ASIDE}-2")), "second");
    }

    #[test]
    fn what_is_there_or_linked_from_outside_is_closed_before_it_runs() {
        let (_tmp, project, beside) = project();
        fs::hard_link(beside.join("out.txt"), project.join("shared.txt")).unwrap();
        // Two names in the project are both put back by an undo.
        fs::hard_link(project.join("src/a.txt"), project.join("src/b.txt")).unwrap();
        write(project.join("cfg/settings.json"), "{}");
        std::os::unix::fs::symlink("cfg", project.join(".claude")).unwrap();
        let (opening, before) = before(&project).unwrap();
        let mut want: Vec<PathBuf> = [".git", "app/.claude/settings.json", "cfg", "shared.txt"]
            .iter()
            .map(|p| project.join(p))
            .collect();
        want.sort();
        assert_eq!(opening.closed, want);
        assert!(before.set_aside_new().is_empty());
        // The same name, pointing somewhere else.
        fs::remove_file(project.join(".claude")).unwrap();
        std::os::unix::fs::symlink("src", project.join(".claude")).unwrap();
        assert_eq!(before.set_aside_new().len(), 1);
    }
}
