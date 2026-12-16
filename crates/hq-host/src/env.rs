//! What a pane's process may inherit. The host starts from an empty
//! environment and copies only these names, so markers and secrets of whatever
//! launched the host (another agent session, provider keys) never reach an
//! agent unless the caller passes them explicitly.
//!
//! Credential handles are left out on purpose: `SSH_AUTH_SOCK` would let an
//! agent sign with the user's keys, and `XDG_RUNTIME_DIR` reaches the user's
//! dbus, gpg and systemd sockets. A caller that wants one passes it as an
//! explicit extra in the spawn request.

const ALLOWED_EXACT: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LANGUAGE",
    "TMPDIR",
    "TZ",
    "COLORTERM",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_STATE_HOME",
];
const ALLOWED_PREFIX: &[&str] = &["LC_"];

/// The terminal type every pane gets: the emulator understands it.
const TERM_VALUE: &str = "xterm-256color";

fn allowed(name: &str) -> bool {
    ALLOWED_EXACT.contains(&name) || ALLOWED_PREFIX.iter().any(|p| name.starts_with(p))
}

/// The inherited part, from any variable source.
pub fn filter_env(vars: impl IntoIterator<Item = (String, String)>) -> Vec<(String, String)> {
    vars.into_iter().filter(|(k, _)| allowed(k)).collect()
}

/// Full environment for a pane: allowlisted parent variables, `TERM`, then the
/// caller's explicit extras (which win). Variables that are not valid UTF-8 are
/// skipped rather than aborting the spawn.
pub fn pane_env(extra: &[(String, String)]) -> Vec<(String, String)> {
    let utf8 = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)));
    let mut env = filter_env(utf8);
    // A host started from a desktop app or a service has a short PATH, and a sandboxed helper is
    // exec'd directly, so the folders tools are usually installed in are added here.
    env.retain(|(name, _)| name != "PATH");
    env.push((
        "PATH".into(),
        crate::exec::search_path().to_string_lossy().into_owned(),
    ));
    env.push(("TERM".into(), TERM_VALUE.into()));
    for (k, v) in extra {
        env.retain(|(name, _)| name != k);
        env.push((k.clone(), v.clone()));
    }
    env
}

/// Environment variables to inject into a linked git worktree spawn when `sccache` is installed
/// on `search_path`: `RUSTC_WRAPPER=sccache` and a shared `SCCACHE_DIR` so parallel worktrees
/// reuse compiled Rust artifacts instead of rebuilding from scratch.
///
/// Returns empty when `cwd` is not a linked worktree or `sccache` is not found on `search_path`.
pub fn sccache_worktree_env_with(
    cwd: &std::path::Path,
    search_path: &std::ffi::OsStr,
    host_sccache_dir: Option<&std::path::Path>,
    xdg_cache_home: Option<&std::path::Path>,
    home: Option<&std::path::Path>,
) -> Vec<(String, String)> {
    if crate::linked_git::linked_git_dirs(cwd).is_none() {
        return Vec::new();
    }
    if which::which_in("sccache", Some(search_path), std::path::Path::new("/")).is_err() {
        return Vec::new();
    }
    let mut out = vec![("RUSTC_WRAPPER".to_string(), "sccache".to_string())];
    let cache_dir = host_sccache_dir
        .filter(|p| !p.as_os_str().is_empty())
        .map(std::path::Path::to_path_buf)
        .or_else(|| {
            xdg_cache_home
                .filter(|p| !p.as_os_str().is_empty())
                .map(|p| p.join("hq-sccache"))
        })
        .or_else(|| {
            home.filter(|p| !p.as_os_str().is_empty())
                .map(|p| p.join(".cache").join("hq-sccache"))
        });
    if let Some(dir) = cache_dir {
        out.push((
            "SCCACHE_DIR".to_string(),
            dir.to_string_lossy().into_owned(),
        ));
    }
    out
}

/// Detects `sccache` on the host's `search_path` and returns worktree cache environment variables
/// (`RUSTC_WRAPPER=sccache` and shared `SCCACHE_DIR`) when `cwd` is a linked git worktree.
pub fn sccache_worktree_env(cwd: &std::path::Path) -> Vec<(String, String)> {
    let path = crate::exec::search_path();
    let host_sccache = std::env::var_os("SCCACHE_DIR").map(std::path::PathBuf::from);
    let xdg_cache = std::env::var_os("XDG_CACHE_HOME").map(std::path::PathBuf::from);
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    sccache_worktree_env_with(
        cwd,
        &path,
        host_sccache.as_deref(),
        xdg_cache.as_deref(),
        home.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(names: &[&str]) -> Vec<(String, String)> {
        names
            .iter()
            .map(|n| (n.to_string(), "x".to_string()))
            .collect()
    }

    #[test]
    fn agent_markers_and_credential_handles_are_dropped() {
        let kept = filter_env(pairs(&[
            "CLAUDE_CODE_CHILD_SESSION",
            "CLAUDECODE",
            "CLAUDE_CODE_MESSAGING_TOKEN",
            "GITHUB_PERSONAL_ACCESS_TOKEN",
            "OPENROUTER_API_KEY",
            "HQ_SESSION_ID",
            "SSH_AUTH_SOCK",
            "XDG_RUNTIME_DIR",
            "DISPLAY",
            "PATH",
            "LC_ALL",
            "XDG_CONFIG_HOME",
        ]));
        let names: Vec<&str> = kept.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["PATH", "LC_ALL", "XDG_CONFIG_HOME"]);
    }

    #[test]
    fn a_pane_can_find_tools_under_home_and_the_system_folders() {
        let env = pane_env(&[]);
        let path = env
            .iter()
            .find(|(n, _)| n == "PATH")
            .map(|(_, v)| v.clone());
        let dirs: Vec<std::path::PathBuf> = std::env::split_paths(&path.unwrap()).collect();
        assert!(dirs.contains(&std::path::PathBuf::from("/usr/local/bin")));
        if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
            assert!(dirs.contains(&std::path::PathBuf::from(home).join(".local/bin")));
        }
    }

    #[test]
    fn extras_win_and_term_is_set() {
        let env = pane_env(&[
            ("TERM".into(), "dumb".into()),
            ("HQ_SESSION_ID".into(), "hs-1".into()),
            ("SSH_AUTH_SOCK".into(), "/tmp/agent.sock".into()),
        ]);
        let get = |k: &str| {
            env.iter()
                .rev()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("TERM"), Some("dumb"));
        assert_eq!(get("HQ_SESSION_ID"), Some("hs-1"));
        assert_eq!(get("SSH_AUTH_SOCK"), Some("/tmp/agent.sock"));
    }

    #[cfg(unix)]
    #[test]
    fn sccache_is_injected_for_linked_worktrees_only_when_present_on_path() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();

        // Create a linked worktree and a plain checkout.
        let gitdir = root.join("main/.git/worktrees/wt1");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
        let wt = root.join("wt1");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        let plain = root.join("plain");
        std::fs::create_dir_all(plain.join(".git")).unwrap();

        // Bin dir with executable sccache, and an empty bin dir.
        let bin_with = root.join("bin-with");
        let bin_empty = root.join("bin-empty");
        std::fs::create_dir_all(&bin_with).unwrap();
        std::fs::create_dir_all(&bin_empty).unwrap();
        let sccache = bin_with.join("sccache");
        std::fs::write(&sccache, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&sccache, std::fs::Permissions::from_mode(0o755)).unwrap();

        let home = root.join("home");
        // Present + linked worktree => injects RUSTC_WRAPPER=sccache and shared SCCACHE_DIR.
        let got = sccache_worktree_env_with(&wt, bin_with.as_os_str(), None, None, Some(&home));
        assert_eq!(
            got,
            vec![
                ("RUSTC_WRAPPER".to_string(), "sccache".to_string()),
                (
                    "SCCACHE_DIR".to_string(),
                    home.join(".cache/hq-sccache")
                        .to_string_lossy()
                        .into_owned(),
                ),
            ]
        );

        // Host SCCACHE_DIR wins over default.
        let custom = root.join("shared-sccache");
        let got_custom =
            sccache_worktree_env_with(&wt, bin_with.as_os_str(), Some(&custom), None, Some(&home));
        assert_eq!(
            got_custom[1],
            (
                "SCCACHE_DIR".to_string(),
                custom.to_string_lossy().into_owned()
            )
        );

        // Missing sccache => injects nothing.
        assert!(
            sccache_worktree_env_with(&wt, bin_empty.as_os_str(), None, None, Some(&home))
                .is_empty()
        );

        // Plain checkout (not a worktree) => injects nothing even when sccache is present.
        assert!(
            sccache_worktree_env_with(&plain, bin_with.as_os_str(), None, None, Some(&home))
                .is_empty()
        );

        // Caller explicit override wins in pane_env.
        let mut extra = got;
        extra.push(("RUSTC_WRAPPER".to_string(), String::new()));
        let final_env = pane_env(&extra);
        let wrapper = final_env
            .iter()
            .rev()
            .find(|(k, _)| k == "RUSTC_WRAPPER")
            .map(|(_, v)| v.as_str());
        assert_eq!(wrapper, Some(""));
    }
}
