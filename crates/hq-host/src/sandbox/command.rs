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

/// HQ's paths for one launch in `cwd` (see [`crate::guarded_files`]).
pub(super) fn launch_paths(
    hq: &HqPaths,
    profile: Profile,
    home: &Path,
    cwd: &Path,
    bwrap: bool,
) -> HqPaths {
    let dirs: Vec<PathBuf> = std::env::split_paths(&crate::exec::search_path()).collect();
    let project = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    crate::guarded_files::for_launch(hq, profile, home, &project, &dirs, bwrap)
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

/// What a sealed command may read below the home folder besides the folders the owner sees there:
/// where toolchains keep their programs, git's settings and the owner's notes. Named one by one, as
/// any other hidden folder may hold a login nobody listed.
const SEALED_READABLE: &[&str] = &[
    ".local/bin",
    ".local/lib",
    ".local/share/fnm",
    ".local/share/mise",
    ".local/share/uv",
    ".config/git",
    ".cargo/bin",
    ".rustup",
    ".nvm",
    ".bun/bin",
    ".volta",
    ".pyenv",
    ".rbenv",
    ".asdf",
    ".deno/bin",
    ".gitconfig",
    ".gitignore_global",
    ".terminfo",
    ".vault/Notebooks",
];

/// The devices a sealed command may write on macOS, named one by one: a serial port or a disk is in
/// `/dev` too. Bubblewrap gives it a `/dev` of its own with little more than these.
const SEALED_DEVICES: &[&str] = &[
    "/dev/null",
    "/dev/zero",
    "/dev/tty",
    "/dev/stdout",
    "/dev/stderr",
    "/dev/dtracehelper",
];

/// What a sealed command may change: the folder it runs in, but for `closed`, which no restore
/// point could bring back (`restore::not_kept`).
pub(crate) struct Opening {
    pub closed: Vec<PathBuf>,
}

/// `argv` where it can only look: nothing on the disk can be written but `scratch` (and the folder
/// it runs in, with an `opening`), no network and
/// no socket, no plugged in device, no login, nothing of HQ's, and below the home folder only what the owner sees in it
/// (no hidden folder but [`SEALED_READABLE`], no `Library`: mail, keychains, app data).
///
/// Unlike [`wall_command`] there is no running without it: a machine that cannot make the wall is
/// an error, so a command nobody approved never runs in the open.
pub(crate) fn seal_command(
    run_dir: &Path,
    hq: &HqPaths,
    cwd: &Path,
    scratch: &Path,
    opening: Option<&Opening>,
    argv: &[String],
) -> Result<Wrapped, HostError> {
    let backend = backend().ok_or_else(|| {
        HostError::Sandbox(
            "this computer has no sandbox program, so it cannot run a command sealed off".into(),
        )
    })?;
    let home = home().ok_or_else(|| HostError::Io("HOME is not set".into()))?;
    let home = home.canonicalize().unwrap_or(home);
    seal_command_in(&home, run_dir, hq, cwd, scratch, opening, argv, backend)
}

#[allow(clippy::too_many_arguments)]
fn seal_command_in(
    home: &Path,
    run_dir: &Path,
    hq: &HqPaths,
    cwd: &Path,
    scratch: &Path,
    opening: Option<&Opening>,
    argv: &[String],
    backend: &Backend,
) -> Result<Wrapped, HostError> {
    let claude = default_claude(home);
    let bwrap = matches!(backend, Backend::Bwrap(_));
    let spec = SandboxSpec {
        mode: Mode::Process,
        profile: Profile::Open,
        hide_credentials: true,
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
        kind: None,
        bwrap,
        hq: &hq,
    };
    let policy = sealed_policy(&target, wall(&spec, &target, None)?, scratch, opening);
    wrap(backend, &policy, argv).map_err(|e| HostError::Sandbox(e.to_string()))
}

/// The folders and files right below the home folder that the owner sees there.
fn seen_below(home: &Path) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            !name.starts_with('.') && !name.eq_ignore_ascii_case("library")
        })
        .map(|e| e.path())
}

/// Every folder between `project` and each of `closed`: moved aside, one would take what is closed
/// with it to a place that is open.
fn parents_within(project: &Path, closed: &[PathBuf]) -> Vec<PathBuf> {
    let mut parents: Vec<PathBuf> = closed
        .iter()
        .flat_map(|p| p.ancestors().skip(1))
        .filter(|a| a.starts_with(project) && *a != project)
        .map(Path::to_path_buf)
        .collect();
    parents.sort();
    parents.dedup();
    parents
}

/// The `.env` files in `project`, nearest first, as far as a quick look finds them: the command may
/// name one in a way nobody reads in its words.
fn env_files(project: &Path) -> Vec<PathBuf> {
    const DEPTH: usize = 5;
    const ENTRIES: usize = 20_000;
    const NOT_THERE: &[&str] = &[".git", "node_modules", "target", ".venv"];
    let mut found = Vec::new();
    let mut seen = 0;
    let mut level = vec![project.to_path_buf()];
    for _ in 0..DEPTH {
        let mut below = Vec::new();
        for entry in level.iter().filter_map(|d| std::fs::read_dir(d).ok()) {
            for entry in entry.flatten() {
                seen += 1;
                if seen > ENTRIES {
                    return found;
                }
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
                if is_dir && !NOT_THERE.contains(&&*name) {
                    below.push(entry.path());
                } else if !is_dir
                    && (name == ".env" || name.starts_with(".env."))
                    && !hq_core::private_details::is_env_template(&name)
                {
                    // Behind a link it is the file itself that is closed.
                    found.extend(entry.path().canonicalize());
                }
            }
        }
        level = below;
    }
    found
}

fn sealed_policy(
    t: &Target,
    wall: Wall,
    scratch: &Path,
    opening: Option<&Opening>,
) -> AgentSandbox {
    let home = t.home;
    let Wall {
        project,
        hidden,
        mut masked_files,
        run_dir,
        hq_readonly,
        hq_readonly_files,
        hq_served,
        ..
    } = wall;
    let private_tmp = if t.bwrap {
        canonical(PRIVATE_TMP_ROOTS.iter().map(PathBuf::from))
    } else {
        Vec::new()
    };
    let read_allow = canonical(
        seen_below(home)
            .chain(under(home, SEALED_READABLE))
            .chain(crate::git_includes::included_files(home))
            // A link among them must not open the home folder again.
            .filter(|p| p.canonicalize().is_ok_and(|real| !home.starts_with(real))),
    );
    // Its own folder outside the home folder (an external disk), which the limits on other people's
    // folders would close. Never one that holds the home folder.
    let elsewhere =
        (!project.starts_with(home) && !home.starts_with(&project)).then(|| project.clone());
    let outer: Vec<PathBuf> = read_allow.iter().cloned().chain(elsewhere).collect();
    masked_files.extend(control_sockets());
    // Seatbelt closes them by their name, wherever they are (`hq-sandbox`, `ALONE_DENIALS`).
    if t.bwrap {
        masked_files.extend(env_files(&project));
    }
    masked_files.retain(|p| {
        !t.bwrap
            || (p.exists()
                && parent_is_real(p)
                && !private_tmp.iter().any(|tmp| p.starts_with(tmp))
                // Under the home folder only what is let in can be mounted on; the rest is gone.
                && (!p.starts_with(home) || read_allow.iter().any(|a| p.starts_with(a))))
    });
    let macos = cfg!(target_os = "macos");
    let on_macos = |list: &[&str]| -> Vec<String> {
        if macos {
            list.iter().map(|s| s.to_string()).collect()
        } else {
            Vec::new()
        }
    };
    // The settings and hooks another program would run later stay closed too, as for an agent, and
    // so does what HQ keeps there.
    let closed: Vec<PathBuf> = opening
        .map(|o| {
            o.closed
                .iter()
                .cloned()
                .chain(under(&project, PROJECT_READONLY))
                .chain(hq_readonly)
                .chain(hq_readonly_files)
                .chain(hq_served)
                // Outside the folder nothing can be written, and a mount there would show it.
                .filter(|p| p.starts_with(&project) && (!t.bwrap || p.exists()))
                .collect()
        })
        .unwrap_or_default();
    AgentSandbox {
        pinned_dirs: parents_within(&project, &closed),
        readonly_subpaths: closed,
        project,
        open_filesystem: false,
        readonly_project: opening.is_none(),
        alone: true,
        // Bubblewrap gives it an empty temporary folder of its own.
        writable: if t.bwrap {
            Vec::new()
        } else {
            canonical([scratch.to_path_buf(), PathBuf::from("/dev/fd")])
        },
        writable_files: if t.bwrap {
            Vec::new()
        } else {
            SEALED_DEVICES.iter().map(PathBuf::from).collect()
        },
        readonly_files: Vec::new(),
        denied_programs: on_macos(DENIED_PROGRAMS)
            .into_iter()
            .map(PathBuf::from)
            .collect(),
        denied_services: on_macos(DENIED_SERVICES),
        masked_files,
        hidden_dirs: hidden,
        private_tmp,
        read_restrictions: outer_restrictions(&outer)
            .into_iter()
            .chain([ReadRestriction {
                root: home.to_path_buf(),
                allow: read_allow,
                list_root: true,
            }])
            .collect(),
        hide_other_processes: true,
        denied_sockets: vec![server::socket_path(&run_dir)],
        network: Network::Off,
    }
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
        p.hq = crate::guarded_files::for_launch(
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
        let hq = crate::guarded_files::for_launch(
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

    impl Place {
        /// Runs `argv` sealed in `cwd`. `None` with no sandbox here.
        fn sealed(&self, cwd: &Path, argv: &[&str]) -> Option<std::process::Output> {
            self.sealed_with(cwd, None, argv)
        }

        fn sealed_with(
            &self,
            cwd: &Path,
            opening: Option<&Opening>,
            argv: &[&str],
        ) -> Option<std::process::Output> {
            let backend = backend()?;
            let scratch = tempfile::tempdir().unwrap();
            let argv: Vec<String> = argv.iter().map(|w| w.to_string()).collect();
            let w = seal_command_in(
                &self.home,
                &self.run_dir,
                &self.hq,
                cwd,
                scratch.path(),
                opening,
                &argv,
                backend,
            )
            .expect("the wall can be made here");
            Some(
                Command::new(&w.program)
                    .args(&w.args)
                    .current_dir(cwd)
                    // As `exec` does: its own folder on macOS, bubblewrap's empty one on Linux.
                    .env(
                        "TMPDIR",
                        if cfg!(target_os = "macos") {
                            scratch.path()
                        } else {
                            Path::new("/tmp")
                        },
                    )
                    .stdin(Stdio::null())
                    .output()
                    .unwrap(),
            )
        }

        fn sealed_sh(&self, cwd: &Path, script: &str) -> Option<String> {
            let out = self.sealed(cwd, &["sh", "-c", script])?;
            Some(format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ))
        }
    }

    #[test]
    fn a_sealed_command_reads_the_owners_folders_and_no_secret() {
        let p = place();
        std::fs::create_dir_all(p.home.join("Documents/app")).unwrap();
        std::fs::write(p.home.join("Documents/app/notes.txt"), "plain\n").unwrap();
        std::fs::create_dir_all(p.home.join(".vault/Notebooks/Acme")).unwrap();
        std::fs::write(p.home.join(".vault/Notebooks/Acme/logo.md"), "logo\n").unwrap();
        std::fs::create_dir_all(p.home.join(".mystery")).unwrap();
        std::fs::write(p.home.join(".mystery/token"), SECRET).unwrap();
        std::fs::create_dir_all(p.home.join(".config/unlisted-tool")).unwrap();
        std::fs::write(p.home.join(".config/unlisted-tool/login"), SECRET).unwrap();
        let root = p.home.parent().unwrap().display().to_string();
        let top = PathBuf::from("/");
        let system = PathBuf::from("/usr");
        for cwd in [
            &p.project,
            &p.home,
            &p.home.join("Documents/app"),
            &top,
            &system,
        ] {
            let Some(out) = p.sealed_sh(
                cwd,
                &format!(
                    "cat {0}/Documents/app/notes.txt {0}/.vault/Notebooks/Acme/logo.md; \
                     grep -rl {SECRET} {root} 2>/dev/null; echo DONE",
                    p.home.display()
                ),
            ) else {
                return;
            };
            assert_eq!(out, "plain\nlogo\nDONE\n", "in {}", cwd.display());
        }
    }

    /// The words of a command are read for `.env`, and a program can spell it in two halves.
    #[test]
    fn a_projects_env_files_are_closed_to_a_sealed_command_however_it_names_them() {
        let p = place();
        std::fs::create_dir_all(p.project.join("web/app")).unwrap();
        for file in [".env", "web/.env.local", "web/app/.env"] {
            std::fs::write(p.project.join(file), SECRET).unwrap();
        }
        std::os::unix::fs::symlink("web/app/.env", p.project.join("settings")).unwrap();
        std::fs::write(p.project.join("web/env.txt"), "plain\n").unwrap();
        let opening = Opening { closed: Vec::new() };
        for opening in [None, Some(&opening)] {
            let Some(out) = p.sealed_with(
                &p.project,
                opening,
                &[
                    "sh",
                    "-c",
                    "n=en; cat .${n}v web/.${n}v.local settings web/env.txt; mv web/.${n}v.local x; cat x; \
                     grep -r TOP . ; echo DONE",
                ],
            ) else {
                return;
            };
            assert_eq!(String::from_utf8_lossy(&out.stdout), "plain\nDONE\n");
            let kept = std::fs::read_to_string(p.project.join("web/.env.local"));
            assert_eq!(kept.unwrap(), SECRET);
        }
    }

    #[test]
    fn a_sealed_command_writes_nothing_and_has_no_way_out() {
        let p = place();
        std::fs::create_dir_all(p.home.join("Documents")).unwrap();
        let before = std::fs::read_to_string(p.project.join("README")).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let top = PathBuf::from("/");
        for cwd in [&p.project, &p.home, &top] {
            let Some(out) = p.sealed_sh(
                cwd,
                &format!(
                    "for f in here {0}/x {0}/Documents/x {0}/.config/x {1}/README {1}/x /etc/x; do \
                     (echo w > $f) 2>/dev/null && echo WROTE $f; done; \
                     rm -f {1}/README 2>/dev/null && echo REMOVED; \
                     (echo t > ${{TMPDIR:-/tmp}}/t) && echo scratch; \
                     bash -c '(exec 3<>/dev/tcp/127.0.0.1/{port}) 2>/dev/null && echo REACHED'; \
                     echo DONE",
                    p.home.display(),
                    p.project.display(),
                ),
            ) else {
                return;
            };
            assert_eq!(out, "scratch\nDONE\n", "in {}", cwd.display());
        }
        assert_eq!(
            std::fs::read_to_string(p.project.join("README")).unwrap(),
            before
        );
    }

    /// On a Mac this is also what tries the rules for devices, services and signals for real.
    #[test]
    fn a_sealed_command_reaches_no_other_program_and_still_works() {
        let p = place();
        let mut other = Command::new("sleep").arg("60").spawn().unwrap();
        let script = format!(
            "kill {} 2>/dev/null && echo KILLED; echo x > /dev/null && echo null; \
             sleep 30 & kill $! && echo own; awk 'BEGIN {{ print 1 + 1 }}'; \
             bash -c 'cat <(echo pipe)'",
            other.id()
        );
        let out = p.sealed(&p.project, &["sh", "-c", &script]);
        let running = other.try_wait().unwrap().is_none();
        other.kill().unwrap();
        other.wait().unwrap();
        assert!(running, "it stopped a program outside");
        if let Some(out) = out {
            // Only what it prints: the Mac's shell also reports the stopped `sleep` as an error.
            let printed = String::from_utf8_lossy(&out.stdout);
            assert_eq!(printed, "null\nown\n2\npipe\n", "{out:?}");
        }
    }

    #[test]
    fn a_sealed_command_runs_a_program_and_gives_back_its_answer_and_exit_code() {
        let p = place();
        let Some(out) = p.sealed(&p.project, &["sh", "-c", "wc -c < README; exit 3"]) else {
            return;
        };
        assert_eq!(out.status.code(), Some(3));
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "1");
    }

    /// The folder is the command's to change, except for what no restore point holds.
    #[test]
    fn a_command_let_into_its_folder_changes_only_what_can_be_put_back() {
        let p = place();
        let git = |args: &[&str]| {
            let out = Command::new("git").args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {out:?}");
        };
        let nested = p.project.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        for repo in [&p.project, &nested] {
            git(&["-C", &repo.to_string_lossy(), "init", "-q"]);
        }
        for (file, text) in [
            (".gitignore", "data/\n*.sqlite\n"),
            ("src/a.txt", "a\n"),
            ("src/shop.sqlite", "rows"),
            ("data/only-copy", "rows"),
            ("nested/work", "x"),
        ] {
            let path = p.project.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        std::fs::create_dir_all(p.home.join("Documents")).unwrap();
        let opening = Opening {
            closed: crate::restore::not_kept(&p.project).unwrap(),
        };
        let script = format!(
            "echo b >> src/a.txt && echo new > made && rm README && echo changed; \
             rm -rf data .git nested src/shop.sqlite 2>/dev/null; \
             (echo w > src/shop.sqlite) 2>/dev/null && echo OVERWROTE; \
             mv src moved 2>/dev/null; rm -f moved/shop.sqlite 2>/dev/null; \
             (echo w > .git/hooks/pre-commit) 2>/dev/null && echo HOOK; \
             (echo w > {0}/Documents/x) 2>/dev/null && echo OUTSIDE; \
             (echo w > ../beside) 2>/dev/null && echo BESIDE; echo DONE",
            p.home.display()
        );
        let Some(out) = p.sealed_with(&p.project, Some(&opening), &["sh", "-c", &script]) else {
            return;
        };
        let printed = String::from_utf8_lossy(&out.stdout);
        assert_eq!(printed, "changed\nDONE\n", "{out:?}");
        let kept = |file: &str| std::fs::read_to_string(p.project.join(file)).unwrap_or_default();
        assert_eq!(kept("made"), "new\n");
        assert_eq!(kept("data/only-copy"), "rows");
        assert_eq!(kept("src/shop.sqlite"), "rows");
        assert_eq!(kept("nested/work"), "x");
        assert!(p.project.join(".git/HEAD").exists());
        assert!(nested.join(".git/HEAD").exists());
        assert!(!p.project.join("README").exists());
    }
}
