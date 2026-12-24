//! The open profile's wall around one command HQ runs by itself, rather than around an agent.
//!
//! HQ runs some commands in the owner's work folders without a card: looks, builds, tests, local
//! git. Those folders are where agents write, so such a command can run code an agent wrote (a
//! test, a hook, a program named in the repository's own configuration). It gets the wall that
//! agent had: everything a terminal has, except HQ itself and, unless the command needs them, the
//! owner's logins.

use super::*;
use hq_sandbox::Wrapped;

/// The name the wall is made under. No agent has it, so none of an agent's own files open.
const NAME: &str = "host-command";

/// HQ's paths for one launch in `cwd` (see [`crate::owner_files`]).
pub(super) fn launch_paths(
    hq: &HqPaths,
    profile: Profile,
    home: &Path,
    cwd: &Path,
    bwrap: bool,
) -> HqPaths {
    let dirs: Vec<PathBuf> = std::env::split_paths(&crate::exec::search_path()).collect();
    let project = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    crate::owner_files::for_launch(hq, profile, home, &project, &dirs, bwrap)
}

/// Makes the protected folders that are not there yet, as a launch does: bubblewrap can only keep a
/// program out of what exists.
pub(crate) fn make_protected(hq: &HqPaths, cwd: &Path) {
    if let (Some(Backend::Bwrap(_)), Some(home)) = (backend(), home()) {
        let home = home.canonicalize().unwrap_or(home);
        make_missing(Profile::Open, &home, Some(&default_claude(&home)), cwd, hq);
    }
}

fn default_claude(home: &Path) -> ClaudeConfig {
    ClaudeConfig {
        dir: home.join(DEFAULT_CLAUDE_DIR),
        json_dir: home.to_path_buf(),
        is_default: true,
    }
}

/// `argv` inside the wall. `None` when this machine has no sandbox program: its agents have no
/// wall either, so the command runs as it did before there was one.
pub(crate) fn wall_command(
    run_dir: &Path,
    hq: &HqPaths,
    cwd: &Path,
    hide_credentials: bool,
    argv: &[String],
) -> Result<Option<Wrapped>, HostError> {
    let Some(backend) = backend() else {
        return Ok(None);
    };
    let home = home().ok_or_else(|| HostError::Io("HOME is not set".into()))?;
    let home = home.canonicalize().unwrap_or(home);
    wall_command_in(&home, run_dir, hq, cwd, hide_credentials, argv, backend).map(Some)
}

fn wall_command_in(
    home: &Path,
    run_dir: &Path,
    hq: &HqPaths,
    cwd: &Path,
    hide_credentials: bool,
    argv: &[String],
    backend: &Backend,
) -> Result<Wrapped, HostError> {
    let claude = default_claude(home);
    // A look at a coding agent's own program (`codex --version`) keeps that agent's state.
    let program = argv
        .first()
        .and_then(|p| Path::new(p).file_name())
        .and_then(|n| n.to_str())
        .map(agent_kind);
    let bwrap = matches!(backend, Backend::Bwrap(_));
    let spec = SandboxSpec {
        mode: Mode::Process,
        profile: Profile::Open,
        hide_credentials,
        ..SandboxSpec::none()
    };
    let hq = launch_paths(hq, Profile::Open, home, cwd, bwrap);
    let target = Target {
        name: NAME,
        cwd,
        run_dir,
        claude: &claude,
        codex_home: None,
        home,
        kind: program,
        bwrap,
        hq: &hq,
    };
    let policy = policy(&spec, &target, None, None)?;
    wrap(backend, &policy, argv).map_err(|e| HostError::Sandbox(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    const SECRET: &str = "TOP-SECRET-VALUE";

    /// A made-up home, host folder, vault and project. Not under the system temporary folder.
    struct Place {
        _tmp: tempfile::TempDir,
        home: PathBuf,
        run_dir: PathBuf,
        project: PathBuf,
        hq: HqPaths,
    }

    fn place() -> Place {
        let tmp = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (home, run_dir, project) = (root.join("home"), root.join("run"), root.join("project"));
        let vault = home.join(".vault");
        for (path, text) in [
            (home.join(".hq/config.yaml"), SECRET),
            (home.join(".hq/browser/logins.key"), SECRET),
            (home.join(".ssh/id_test"), SECRET),
            (home.join(".config/gh/hosts.yml"), SECRET),
            (home.join(".azure/msal_token_cache.json"), SECRET),
            (home.join(".config/gcloud/credentials.db"), SECRET),
            (home.join(".config/gws-work/token.json"), SECRET),
            (home.join(".cargo/credentials.toml"), SECRET),
            (home.join(".config/google-chrome/Default/Cookies"), SECRET),
            (home.join(".mozilla/firefox/x.default/logins.json"), SECRET),
            (
                home.join("Library/Application Support/Google/Chrome/Default/Login Data"),
                SECRET,
            ),
            (
                home.join(".local/share/online.agenthq.desktop/localstorage"),
                SECRET,
            ),
            (
                home.join("Library/WebKit/online.agenthq.desktop/LocalStorage"),
                SECRET,
            ),
            (
                home.join("Library/HTTPStorages/online.agenthq.desktop.binarycookies"),
                SECRET,
            ),
            (vault.join("_data/vault.db"), SECRET),
            (run_dir.join("operator.token"), SECRET),
            (home.join(".zshrc"), "source ~/shell/aliases.zsh\n"),
            (home.join("shell/aliases.zsh"), "# aliases\n"),
            (
                home.join(".gitconfig"),
                "[include]\n\tpath = ~/.gitconfig-work\n",
            ),
            (home.join(".gitconfig-work"), "[user]\n"),
            (home.join(".oh-my-zsh/oh-my-zsh.sh"), "# omz\n"),
            (home.join("Cellar/gh/2/bin/gh"), "#!/bin/sh\n"),
            (home.join(".local/bin/tool"), "#!/bin/sh\n"),
            (project.join("README"), "x"),
        ] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        std::os::unix::fs::symlink(home.join("Cellar/gh/2/bin/gh"), home.join(".local/bin/gh"))
            .unwrap();
        Place {
            _tmp: tmp,
            hq: HqPaths::new(Some(&vault), &[]),
            home,
            run_dir,
            project,
        }
    }

    impl Place {
        /// Runs `script` as HQ runs an unasked command in the project. `None` with no sandbox here.
        fn run(&self, hide_credentials: bool, script: &str) -> Option<String> {
            self.run_from(&self.project, hide_credentials, script)
        }

        fn run_from(&self, cwd: &Path, hide_credentials: bool, script: &str) -> Option<String> {
            let backend = backend()?;
            let argv = ["sh", "-c", script].map(String::from);
            let w = wall_command_in(
                &self.home,
                &self.run_dir,
                &self.hq,
                cwd,
                hide_credentials,
                &argv,
                backend,
            )
            .expect("the wall can be made here");
            let out = Command::new(&w.program)
                .args(&w.args)
                .current_dir(cwd)
                .stdin(Stdio::null())
                .output()
                .unwrap();
            Some(format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ))
        }

        /// The files under the made-up home and host folder that hold the secret and can be read.
        fn leaks(&self, hide_credentials: bool) -> Option<Vec<String>> {
            let root = self.home.parent().unwrap().display();
            let out = self.run(
                hide_credentials,
                &format!("grep -rl {SECRET} {root} 2>/dev/null; echo DONE"),
            )?;
            assert!(out.contains("DONE"), "{out}");
            Some(
                out.lines()
                    .filter_map(|l| l.strip_prefix(&format!("{root}/")))
                    .map(str::to_string)
                    .collect(),
            )
        }
    }

    #[test]
    fn a_command_nobody_approved_reads_nothing_of_hqs_and_no_login() {
        let p = place();
        let Some(leaks) = p.leaks(true) else { return };
        assert!(leaks.is_empty(), "{leaks:?}");
    }

    #[test]
    fn a_command_that_needs_a_login_has_it_and_still_nothing_of_hqs() {
        let p = place();
        let Some(mut leaks) = p.leaks(false) else {
            return;
        };
        leaks.sort();
        assert_eq!(
            leaks,
            [
                "home/.azure/msal_token_cache.json",
                "home/.cargo/credentials.toml",
                "home/.config/gcloud/credentials.db",
                "home/.config/gh/hosts.yml",
                "home/.config/gws-work/token.json",
                "home/.ssh/id_test",
            ],
            "the logins, and nothing of the browsers'"
        );
    }

    #[test]
    fn it_cannot_change_what_the_owners_shell_and_git_load() {
        let p = place();
        let home = p.home.display();
        let Some(out) = p.run(
            true,
            &format!(
                "for f in .zshrc shell/aliases.zsh .gitconfig .gitconfig-work .oh-my-zsh/oh-my-zsh.sh .oh-my-zsh/new notes; do \
                 if echo PLANTED >> {home}/$f; then echo \"wrote $f\"; fi; done 2>/dev/null; echo ok > made; echo DONE"
            ),
        ) else {
            return;
        };
        assert_eq!(out, "wrote notes\nDONE\n");
        assert!(
            p.project.join("made").exists(),
            "the project is its to change"
        );
        assert!(
            !std::fs::read_to_string(p.home.join("shell/aliases.zsh"))
                .unwrap()
                .contains("PLANTED")
        );
    }

    /// The program itself and the package it is a link into. (`launch_paths` takes the folders
    /// from this machine's `PATH`, so the made-up ones are named here.)
    #[test]
    fn a_program_hq_runs_with_the_owners_logins_is_not_an_agents_to_change() {
        let Some(backend) = backend() else { return };
        let mut p = place();
        let bwrap = matches!(backend, Backend::Bwrap(_));
        p.hq = crate::owner_files::for_launch(
            &p.hq,
            Profile::Open,
            &p.home,
            &p.project,
            &[p.home.join(".local/bin")],
            bwrap,
        );
        let home = p.home.display();
        let out = p
            .run(
                true,
                &format!(
                    "for f in .local/bin/gh Cellar/gh/2/bin/gh Cellar/gh/2/bin/other .local/bin/tool .local/bin/new; do \
                     if echo PLANTED >> {home}/$f; then echo \"wrote $f\"; fi; done 2>/dev/null; echo DONE"
                ),
            )
            .unwrap();
        assert_eq!(out, "wrote .local/bin/tool\nwrote .local/bin/new\nDONE\n");
    }

    #[test]
    fn a_folder_above_the_home_folder_is_no_project() {
        let p = place();
        let hq = crate::owner_files::for_launch(
            &p.hq,
            Profile::Open,
            &p.home,
            Path::new("/"),
            &[],
            false,
        );
        assert!(hq.readonly_files.contains(&p.home.join(".gitconfig-work")));
        assert!(hq.readonly.contains(&p.home.join(".oh-my-zsh")));
    }

    /// A look with no folder of its own runs at `/`, which is no project to give away.
    #[test]
    fn a_command_run_at_the_top_reads_nothing_of_hqs() {
        let p = place();
        let (home, run) = (p.home.display(), p.run_dir.display());
        let script = format!(
            "cat {home}/.hq/config.yaml {home}/.vault/_data/vault.db {run}/operator.token \
             {home}/.ssh/id_test 2>/dev/null; echo x >>{home}/.zshrc; echo DONE"
        );
        for cwd in [Path::new("/"), &p.home] {
            let Some(out) = p.run_from(cwd, true, &script) else {
                return;
            };
            assert!(!out.contains(SECRET), "{out}");
            assert!(out.contains("DONE"), "{out}");
        }
        let zshrc = std::fs::read_to_string(p.home.join(".zshrc")).unwrap();
        assert!(!zshrc.contains('x'), "{zshrc}");
    }

    /// A host that runs as root must not leave a program inside able to take the mounts away.
    #[test]
    fn root_inside_cannot_take_the_wall_down() {
        let p = place();
        let home = p.home.display();
        let Some(out) = p.run(
            true,
            &format!(
                "umount {home}/.hq 2>/dev/null; cat {home}/.hq/config.yaml 2>/dev/null; \
                 mkdir -p again && mount --bind / again 2>/dev/null; cat again{home}/.hq/config.yaml 2>/dev/null; echo DONE"
            ),
        ) else {
            return;
        };
        assert_eq!(out, "DONE\n");
    }
}
