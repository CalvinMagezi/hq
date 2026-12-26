//! The git directories of a linked worktree, which live outside it, and which of them a strict
//! sandbox opens.

use hq_sandbox::AgentSandbox;
use std::path::{Path, PathBuf};

/// The git directories a linked worktree keeps outside itself: its own `<common>/worktrees/<id>`
/// and the shared `<common>`. Without them a commit in the worktree fails under the strict wall.
///
/// An agent may be able to write the pointer (a folder that is no checkout yet), so it counts only
/// when the other end agrees: the shared folder is a repository, the worktree's own folder sits in
/// its `worktrees/`, and that folder names this project back.
pub(crate) fn linked_git_dirs(project: &Path) -> Option<(PathBuf, PathBuf)> {
    let project = &project.canonicalize().ok()?;
    let pointer = std::fs::read_to_string(project.join(".git")).ok()?;
    let gitdir = Path::new(pointer.trim().strip_prefix("gitdir:")?.trim());
    let gitdir = project.join(gitdir).canonicalize().ok()?;
    let common = std::fs::read_to_string(gitdir.join("commondir")).ok()?;
    let common = gitdir.join(common.trim()).canonicalize().ok()?;
    let back = std::fs::read_to_string(gitdir.join("gitdir")).ok()?;
    let back = gitdir.join(back.trim()).canonicalize().ok()?;
    let is_repository = common.join("HEAD").is_file() && common.join("objects").is_dir();
    (is_repository
        && gitdir.parent() == Some(&common.join("worktrees"))
        && back == project.join(".git"))
    .then_some((gitdir, common))
}

/// Closes the working directory to writes. A linked worktree keeps its index and refs in the main
/// repository's git folder, so that is closed with it. These are read-only mounts (or Seatbelt
/// denies), which win over any writable root that contains them.
pub(crate) fn close_project(built: &mut AgentSandbox) {
    built.readonly_project = true;
    let project = built.project.clone();
    let git = linked_git_dirs(&project)
        .into_iter()
        .flat_map(|(gitdir, common)| [gitdir, common]);
    for dir in std::iter::once(project).chain(git) {
        if !built.readonly_subpaths.contains(&dir) {
            built.readonly_subpaths.push(dir);
        }
    }
}

/// What a commit in a linked worktree writes: the worktree's own git directory and the shared
/// object store, refs and reflogs. The rest of the shared directory (the main checkout's
/// `HEAD`, `index`, `config`, `hooks` and every sibling worktree) stays out of reach.
pub(crate) fn linked_writable(gitdir: &Path, common: &Path) -> Vec<PathBuf> {
    vec![
        gitdir.to_path_buf(),
        common.join("objects"),
        common.join("refs"),
        common.join("logs"),
    ]
}

/// What git reads in the shared directory for any command in a linked worktree (`fetch`,
/// `status`, `log`, `commit`): the repository's `config` (remotes, `core.*`), `HEAD`, `packed-refs`
/// (which `git gc` can create later, so a list of names would miss it), `info/` and `shallow`. It
/// is the whole directory, read-only; what may be written is still only [`linked_writable`] and
/// the shared `config` and `hooks` stay closed to writes. Without a read, a worktree under the
/// strict wall cannot open its own repository's config and every `git` command stops with
/// "Operation not permitted". The directory already readable in a plain checkout, so a worktree
/// reads no more than the main checkout's agent does.
pub(crate) fn linked_readable(common: &Path) -> Vec<PathBuf> {
    // Claude Code loads the main checkout's local settings from a linked worktree and stops on a
    // startup dialog when it cannot. That one file is what an agent in the main checkout reads anyway.
    let local_settings = common
        .file_name()
        .filter(|name| *name == ".git")
        .and_then(|_| common.parent())
        .map(|main| main.join(".claude/settings.local.json"));
    std::iter::once(common.to_path_buf())
        .chain(local_settings)
        .collect()
}

/// Files inside the writable worktree git directory that decide where git reads its
/// configuration from, or what it runs. A planted `commondir` would point git, including the
/// owner's, at a configuration the agent wrote.
pub(crate) fn linked_protected(project: &Path, gitdir: &Path) -> Vec<PathBuf> {
    ["commondir", "gitdir", "config.worktree"]
        .iter()
        .map(|n| gitdir.join(n))
        .chain([project.join(".git")])
        .collect()
}

/// Makes `worktree` a linked worktree named `id` of the repository at `main`, as `git worktree add`
/// writes it, and returns its own git folder.
#[cfg(test)]
pub(crate) fn link_for_test(main: &Path, id: &str, worktree: &Path) -> PathBuf {
    let common = main.join(".git");
    let gitdir = common.join("worktrees").join(id);
    std::fs::create_dir_all(&gitdir).unwrap();
    std::fs::create_dir_all(common.join("objects")).unwrap();
    std::fs::create_dir_all(worktree).unwrap();
    let back = format!("{}/.git\n", worktree.display());
    let pointer = format!("gitdir: {}\n", gitdir.display());
    for (file, text) in [
        (common.join("HEAD"), "ref: refs/heads/main\n"),
        (gitdir.join("commondir"), "../..\n"),
        (gitdir.join("gitdir"), back.as_str()),
        (worktree.join(".git"), pointer.as_str()),
    ] {
        std::fs::write(file, text).unwrap();
    }
    gitdir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_linked_worktree_gets_its_git_dirs_and_a_plain_checkout_gets_none() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let wt = root.join("wt");
        let gitdir = link_for_test(&root.join("main"), "wt", &wt);
        let (found_gitdir, common) = linked_git_dirs(&wt).expect("a linked worktree");
        assert_eq!(found_gitdir, gitdir);
        assert_eq!(common, root.join("main/.git"));
        let writable = linked_writable(&gitdir, &common);
        assert!(writable.contains(&common.join("objects")));
        assert!(
            !writable.contains(&common),
            "the shared directory itself stays closed"
        );
        assert_eq!(
            linked_readable(&common),
            vec![
                common.clone(),
                root.join("main/.claude/settings.local.json")
            ]
        );
        assert_eq!(
            linked_readable(&root.join("bare.git")),
            vec![root.join("bare.git")],
            "a bare repository has no main checkout"
        );
        let guarded = linked_protected(&wt, &gitdir);
        for name in ["commondir", "gitdir"] {
            assert!(guarded.contains(&gitdir.join(name)), "{name} read-only");
        }
        assert!(guarded.contains(&wt.join(".git")));
        std::fs::write(wt.join(".git"), "gitdir: ../main/.git/worktrees/wt\n").unwrap();
        assert_eq!(
            linked_git_dirs(&wt).map(|l| l.0),
            Some(gitdir.clone()),
            "relative pointer"
        );
        let plain = root.join("plain");
        std::fs::create_dir_all(plain.join(".git")).unwrap();
        assert!(linked_git_dirs(&plain).is_none());
    }

    #[test]
    fn a_pointer_the_other_end_does_not_agree_with_opens_nothing() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let put = |path: &str, text: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let project = root.join("base/work/project");
        // The shared folder it names is the whole home.
        put("base/work/project/meta/commondir", "../../..\n");
        put("base/work/project/meta/gitdir", "../.git\n");
        put("base/work/project/.git", "gitdir: meta\n");
        assert!(linked_git_dirs(&project).is_none());
        // Another repository's worktree, which belongs to another folder.
        put("base/other/.git/HEAD", "ref: refs/heads/main\n");
        put("base/other/.git/objects/x", "");
        put("base/other/.git/worktrees/w/commondir", "../..\n");
        put("base/elsewhere/.git", "gitdir: ../other/.git/worktrees/w\n");
        let back = format!("{}/base/elsewhere/.git\n", root.display());
        put("base/other/.git/worktrees/w/gitdir", &back);
        put(
            "base/work/project/.git",
            "gitdir: ../../other/.git/worktrees/w\n",
        );
        assert!(linked_git_dirs(&project).is_none());
        assert!(linked_git_dirs(&root.join("base/elsewhere")).is_some());
    }
}
