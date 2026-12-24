//! Files of the owner's that an agent under the open profile may use but not change, or not see,
//! beyond the fixed lists in `sandbox`: the desktop app's own sign-in, the browsers' data, what the owner's shell and
//! git load every time they start, and the command line programs HQ runs with the owner's logins.
//!
//! All of them are looked up on this machine at launch. Only what exists gets a rule, so an agent
//! can still install a program or a shell framework the owner does not have yet.

use crate::sandbox::{HqPaths, Profile};
use std::path::{Path, PathBuf};

/// The desktop app's bundle identifier, which names the folders its web view keeps its data in.
const DESKTOP_APP_ID: &str = "online.agenthq.desktop";
/// Where the web view keeps the app's site data, on a Mac and on Linux. It holds the owner's
/// sign-in to HQ, so it is as private as `~/.hq`.
const APP_DATA_PARENTS: &[&str] = &[
    "Library/WebKit",
    "Library/HTTPStorages",
    "Library/Caches",
    "Library/Application Support",
    ".local/share",
    ".cache",
    ".config",
];
/// The cookie files beside those folders.
const APP_COOKIE_PARENTS: &[&str] = &["Library/HTTPStorages", "Library/Cookies"];

/// The folders the desktop app's sign-in lives in, whether or not they exist yet.
fn app_data_dirs(home: &Path) -> Vec<PathBuf> {
    APP_DATA_PARENTS
        .iter()
        .map(|parent| home.join(parent).join(DESKTOP_APP_ID))
        .collect()
}

/// The desktop app's cookie files, whether or not they exist yet.
fn app_cookie_files(home: &Path) -> Vec<PathBuf> {
    APP_COOKIE_PARENTS
        .iter()
        .map(|parent| {
            home.join(parent)
                .join(format!("{DESKTOP_APP_ID}.binarycookies"))
        })
        .collect()
}

/// `hq` with what this machine's owner has right now added, for one launch: the desktop app's
/// sign-in and the browsers' data for every profile, and under the open profile, which can write anywhere, the rest of
/// this module. `path_dirs` is where the host looks for programs. Under bubblewrap only what
/// exists is listed, since a mount needs something to land on.
pub(crate) fn for_launch(
    hq: &HqPaths,
    profile: Profile,
    home: &Path,
    project: &Path,
    path_dirs: &[PathBuf],
    bwrap: bool,
) -> HqPaths {
    let there = |p: &PathBuf| !bwrap || p.exists();
    // A command run in the home folder, or above it, was not asked to change what is in it.
    let project = Some(project).filter(|p| !home.starts_with(p));
    let mut out = hq.clone();
    let browsers = hq_core::grants::BROWSER_DATA_DIRS
        .iter()
        .map(|d| home.join(d));
    out.hidden.extend(
        app_data_dirs(home)
            .into_iter()
            .chain(browsers)
            .filter(there),
    );
    out.masked
        .extend(app_cookie_files(home).into_iter().filter(there));
    if profile == Profile::Open {
        let programs = programs_hq_runs(path_dirs);
        out.readonly.extend(packages_of(&programs));
        out.readonly.extend(loaded_dirs(home, project));
        out.readonly_files.extend(programs);
        out.readonly_files.extend(loaded_files(home, project));
    }
    out
}

/// Start files whose `source` lines are followed.
const SHELL_START_FILES: &[&str] = &[
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".profile",
    ".zshenv",
    ".zprofile",
    ".zshrc",
    ".zlogin",
];
/// What a shell or its usual frameworks load by a name no start file spells out.
const SHELL_FILES: &[&str] = &[
    ".aliases",
    ".bash_aliases",
    ".zsh_aliases",
    ".functions",
    ".exports",
    ".p10k.zsh",
    ".fzf.bash",
    ".fzf.zsh",
    ".cargo/env",
    ".nvm/nvm.sh",
    ".nvm/bash_completion",
];
const SHELL_DIRS: &[&str] = &[
    ".oh-my-zsh",
    ".zsh",
    ".bashrc.d",
    ".zshrc.d",
    ".config/zsh",
    ".config/fish",
];
/// A start file is small; a bigger one is not read, so a huge file cannot stall a launch.
const MAX_START_FILE_BYTES: u64 = 256 * 1024;

/// The files the owner's shell and git read when they start, besides the start files themselves:
/// what those source, what `~/.gitconfig` includes, and the usual frameworks. One in `project` is
/// left out, since that is the folder the agent was asked to change.
fn loaded_files(home: &Path, project: Option<&Path>) -> Vec<PathBuf> {
    let sourced = SHELL_START_FILES
        .iter()
        .flat_map(|f| sourced_by(&home.join(f), home));
    kept(
        SHELL_FILES
            .iter()
            .map(|f| home.join(f))
            .chain(sourced)
            .chain(crate::git_includes::included_files(home))
            .filter(|p| p.is_file()),
        project,
    )
}

/// The folders the owner's shell loads scripts from.
fn loaded_dirs(home: &Path, project: Option<&Path>) -> Vec<PathBuf> {
    kept(
        SHELL_DIRS
            .iter()
            .map(|d| home.join(d))
            .filter(|p| p.is_dir()),
        project,
    )
}

fn kept(paths: impl Iterator<Item = PathBuf>, project: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = paths
        .filter(|p| {
            let Some(project) = project else {
                return true;
            };
            !p.canonicalize()
                .is_ok_and(|real| real.starts_with(project) || project.starts_with(&real))
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The files a start file sources, one level deep: `source <path>` and `. <path>`, also after a
/// test on the same line (`[ -s x ] && . x`). Only a plain path under HOME is followed; one built
/// from another variable is not guessed at.
fn sourced_by(file: &Path, home: &Path) -> Vec<PathBuf> {
    let small = std::fs::metadata(file).is_ok_and(|m| m.len() <= MAX_START_FILE_BYTES);
    let Some(text) = small.then(|| std::fs::read_to_string(file).ok()).flatten() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let mut words = line.split_whitespace().peekable();
        while let Some(word) = words.next() {
            if word.starts_with('#') {
                break;
            }
            if matches!(word, "source" | "." | "\\.")
                && let Some(path) = words.peek().and_then(|w| home_path(w, home))
            {
                out.push(path);
            }
        }
    }
    out
}

/// `~/x`, `$HOME/x`, `${HOME}/x` or a full path, quotes and a trailing `;` removed, when it is
/// under HOME.
fn home_path(word: &str, home: &Path) -> Option<PathBuf> {
    let word = word.trim_end_matches(';').replace(['"', '\''], "");
    let path = ["~/", "$HOME/", "${HOME}/"]
        .iter()
        .find_map(|prefix| word.strip_prefix(prefix))
        .map(|rest| home.join(rest))
        .or_else(|| Some(PathBuf::from(&word)).filter(|p| p.is_absolute()))?;
    path.starts_with(home).then_some(path)
}

/// Programs HQ runs outside every sandbox: the ones that use the owner's logins, and the ones that
/// search, read and make documents. A changed copy of one would run with HQ's own reach.
pub(crate) const HQ_RUNS: &[&str] = &[
    "git",
    "gh",
    "gws",
    "az",
    "kubectl",
    "vercel",
    "hq",
    "rg",
    "pandoc",
    "weasyprint",
    "tesseract",
    "pdftotext",
    "pdftoppm",
    "soffice",
    "libreoffice",
];
/// Package folders a program's own code sits in, when the command is a link into one.
const PACKAGE_PARENTS: &[&str] = &["Cellar", "node_modules"];

/// Every copy of [`HQ_RUNS`] in `dirs`.
fn programs_hq_runs(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = HQ_RUNS
        .iter()
        .flat_map(|name| dirs.iter().map(move |d| d.join(name)))
        .filter(|p| p.is_file())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The package folders those copies lead into: a Homebrew program is a link into its `Cellar`
/// folder and an npm one into `node_modules`, where the code it really runs is.
fn packages_of(programs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = programs
        .iter()
        .filter_map(|p| package_of(&p.canonicalize().ok()?))
        .collect();
    out.sort();
    out.dedup();
    out
}

fn package_of(real: &Path) -> Option<PathBuf> {
    let parts: Vec<_> = real.components().collect();
    let at = parts.iter().rposition(|c| {
        PACKAGE_PARENTS
            .iter()
            .any(|p| c.as_os_str() == std::ffi::OsStr::new(p))
    })?;
    // `node_modules/@scope/name` is one package.
    let scoped = parts
        .get(at + 1)?
        .as_os_str()
        .to_string_lossy()
        .starts_with('@');
    let end = at + if scoped { 3 } else { 2 };
    // The program itself has to be below it.
    (end < parts.len()).then(|| parts[..end].iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn home() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        (dir, home)
    }

    #[test]
    fn the_desktop_app_is_the_one_whose_data_is_hidden() {
        let conf = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../apps/desktop/src-tauri/tauri.conf.json"
        );
        let conf: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(conf).unwrap()).unwrap();
        assert_eq!(conf["identifier"], DESKTOP_APP_ID);
    }

    #[test]
    fn what_a_start_file_sources_is_found_however_it_is_written() {
        let (_dir, home) = home();
        write(
            &home.join(".zshrc"),
            &format!(
                "# source ~/commented\nsource ~/one\n[ -s \"$HOME/two\" ] && \\. \"$HOME/two\"\n. '${{HOME}}/three';\nsource {}/four # note\nsource $OTHER/five\nsource /etc/profile\nsource ~/missing\n",
                home.display()
            ),
        );
        for name in [
            "commented",
            "one",
            "two",
            "three",
            "four",
            "five",
            ".aliases",
        ] {
            write(&home.join(name), "x");
        }
        let names: Vec<String> = loaded_files(&home, None)
            .iter()
            .map(|p| p.strip_prefix(&home).unwrap().display().to_string())
            .collect();
        assert_eq!(names, [".aliases", "four", "one", "three", "two"]);
    }

    #[test]
    fn what_the_agent_was_asked_to_change_is_left_to_it() {
        let (_dir, home) = home();
        let project = home.join("dotfiles");
        write(&home.join(".zshrc"), "source ~/dotfiles/aliases.zsh\n");
        write(&project.join("aliases.zsh"), "x");
        std::fs::create_dir_all(home.join(".oh-my-zsh")).unwrap();
        assert!(loaded_files(&home, Some(&project)).is_empty());
        assert_eq!(loaded_files(&home, None).len(), 1);
        assert_eq!(
            loaded_dirs(&home, Some(&project)),
            [home.join(".oh-my-zsh")]
        );
        assert!(loaded_dirs(&home, Some(&home.join(".oh-my-zsh/custom"))).is_empty());
    }

    #[test]
    fn a_login_program_and_the_package_behind_it_are_found() {
        let (_dir, root) = home();
        let bin = root.join("bin");
        write(&bin.join("git"), "x");
        write(&bin.join("other"), "x");
        for (name, target) in [
            ("gh", "Cellar/gh/2.1/bin/gh"),
            ("vercel", "lib/node_modules/vercel/dist/index.js"),
            ("gws", "lib/node_modules/@example/gws/bin/gws"),
        ] {
            write(&root.join(target), "x");
            std::os::unix::fs::symlink(root.join(target), bin.join(name)).unwrap();
        }
        let found = programs_hq_runs(&[bin.clone(), root.join("none")]);
        assert_eq!(
            found,
            ["gh", "git", "gws", "vercel"].map(|n| bin.join(n)),
            "a program without the owner's logins is the agent's to install or change"
        );
        assert_eq!(
            packages_of(&found),
            [
                root.join("Cellar/gh"),
                root.join("lib/node_modules/@example/gws"),
                root.join("lib/node_modules/vercel"),
            ]
        );
    }
}
