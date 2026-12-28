//! Finds credential material in the text of bash commands. Which files count is
//! `hq_tools::secret_paths`.

use std::path::{Path, PathBuf};

pub(super) use hq_tools::secret_paths::is_hqs_own;
#[cfg(test)]
pub(crate) use hq_tools::secret_paths::{HOME_SECRET_PATHS, always_denied_roots_with};
pub use hq_tools::secret_paths::{SecretTier, always_denied_roots, classify_path, strictest_tier};

/// Most matches a glob token may expand to before it counts as suspicious.
const GLOB_MAX_MATCHES: usize = 64;
/// Wall-clock budget for walking the filesystem for one glob token.
const GLOB_TIME_BUDGET: std::time::Duration = std::time::Duration::from_millis(250);

#[cfg(test)]
thread_local!(static PATIENT_GLOBS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// A verdict test calls this so a loaded machine cannot turn an allowed glob into a denial.
#[cfg(test)]
pub(super) fn wait_for_globs_on_this_thread() {
    PATIENT_GLOBS.set(true);
}

fn glob_time_budget() -> std::time::Duration {
    #[cfg(test)]
    if PATIENT_GLOBS.get() {
        return std::time::Duration::from_secs(60);
    }
    GLOB_TIME_BUDGET
}

/// Path that always classifies as a secret (`/proc/*/environ`). A glob that
/// blows its budget is replaced by it, so the call is denied, not waved through.
const GLOB_DENY_SENTINEL: &str = "/proc/self/environ";

/// Name fragments that make an over-budget glob worth denying even when its
/// literal prefix is not near a known credential directory.
const SECRET_NAME_HINTS: &[&str] = &[
    "ssh",
    "ss?",
    "ss*",
    "id_",
    "env",
    "pem",
    "key",
    "secret",
    "credential",
    "aws",
    "gnupg",
    "netrc",
    "token",
    "hosts.yml",
    "config.yaml",
    "wallet",
    "seed",
];

/// Every token in a shell command that could name a file, resolved against
/// `home` (for `~` and `$HOME`) and `cwd` (for relative paths). Tokens are read
/// from the command as written and with quotes removed (so `~/.s''sh` is seen),
/// and glob tokens add the existing files they match. A glob that exceeds its
/// match or time budget and could reach credentials adds a denying sentinel.
pub fn path_tokens(command: &str, home: Option<&Path>, cwd: Option<&Path>) -> Vec<PathBuf> {
    let flat = crate::bash_policy::flatten_shell_text(command);
    let mut tokens: Vec<PathBuf> = [command, flat.as_str()]
        .iter()
        .flat_map(|text| text.split(is_shell_separator))
        .filter(|t| !t.is_empty() && !t.starts_with('-'))
        .filter_map(|t| resolve_token(t, home, cwd))
        .collect();
    let mut extra = Vec::new();
    for token in &tokens {
        match expand_glob(token) {
            GlobOutcome::Matches(found) => extra.extend(found),
            GlobOutcome::OverBudget(found) => {
                extra.extend(found);
                if glob_could_reach_secret(token) {
                    extra.push(PathBuf::from(GLOB_DENY_SENTINEL));
                }
            }
        }
    }
    tokens.extend(extra);
    tokens.extend(swept_stores(&flat, home, cwd, &sweepable_stores(home)));
    tokens
}

/// Programs that read or copy everything under a folder they are given.
const TREE_READERS: &[&str] = &[
    "tar", "bsdtar", "zip", "7z", "7za", "rsync", "ditto", "rclone",
];
/// Programs that do so when asked with `-r`, `-R` or `-a`.
const TREE_READERS_WITH_FLAG: &[&str] = &["cp", "grep", "egrep", "fgrep", "zgrep", "scp", "diff"];
/// Searches that walk folders on their own but leave hidden names out unless told otherwise.
const TREE_SEARCHES: &[&str] = &["rg", "ag"];

/// Of those, the ones whose last word is where the copy goes.
const COPIERS: &[&str] = &["cp", "scp", "rsync", "ditto", "rclone"];

/// The stores a walk can give away. The Mac's `Library` holds stores too, but they are databases a
/// search prints nothing from, and counting them would refuse every search of a home folder.
fn sweepable_stores(home: Option<&Path>) -> Vec<PathBuf> {
    always_denied_roots()
        .into_iter()
        .filter(|store| !home.is_some_and(|h| store.starts_with(h.join("Library"))))
        .filter(|store| store.exists())
        .collect()
}

/// The credential stores a command reads by walking a folder above them (`tar c ~/.hq`,
/// `grep -r key ~`), which name no secret themselves. `cd` is followed, so `cd ~ && tar c .` is
/// seen too. Like the rest of this file it reads the command's text, so the sandbox stays the
/// boundary.
fn swept_stores(
    flat: &str,
    home: Option<&Path>,
    cwd: Option<&Path>,
    stores: &[PathBuf],
) -> Vec<PathBuf> {
    // Where a `cd` in this command went. HQ's own folder says nothing about what is meant.
    let mut moved_to: Option<PathBuf> = None;
    let mut found = Vec::new();
    for segment in flat.split([';', '|', '&', '\n', '(', ')', '`']) {
        let words: Vec<&str> = segment.split_whitespace().collect();
        let place = |word: &str| {
            let path = PathBuf::from(expand_home(word, home));
            match moved_to.as_deref().or(cwd) {
                Some(dir) if path.is_relative() => dir.join(path),
                _ => path,
            }
        };
        if let Some(i) = words.iter().position(|w| matches!(*w, "cd" | "pushd")) {
            moved_to = match words.get(i + 1) {
                Some(word) => Some(place(word)),
                None => home.map(Path::to_path_buf),
            };
            continue;
        }
        let Some((program, args)) = words.iter().enumerate().find_map(|(i, w)| {
            let name = w.rsplit('/').next().unwrap_or(w);
            walks_folders(name, &words[i + 1..]).then_some((name, &words[i + 1..]))
        }) else {
            continue;
        };
        let mut named: Vec<&str> = args
            .iter()
            .copied()
            .filter(|a| !a.starts_with('-'))
            .collect();
        if COPIERS.contains(&program) && named.len() > 1 {
            named.pop();
        }
        let mut folders: Vec<PathBuf> = named
            .iter()
            .map(|a| place(a.trim_end_matches('*')))
            .filter(|p| p.is_dir())
            .collect();
        if folders.is_empty() {
            folders.extend(moved_to.clone());
        }
        let folders: Vec<PathBuf> = folders
            .iter()
            .map(|f| super::paths::resolve_for_check(f))
            .collect();
        let sees_hidden = !TREE_SEARCHES.contains(&program)
            || args.iter().any(|a| {
                matches!(*a, "--hidden" | "--no-ignore" | "--unrestricted")
                    || short_flag(a, &['u', '.', 'a'])
            });
        found.extend(
            stores
                .iter()
                .filter(|store| folders.iter().any(|f| walk_reaches(f, store, sees_hidden))),
        );
    }
    found.into_iter().cloned().collect()
}

/// Whether walking `folder` gets to `store`.
fn walk_reaches(folder: &Path, store: &Path, sees_hidden: bool) -> bool {
    let store = super::paths::resolve_for_check(store);
    store.strip_prefix(folder).is_ok_and(|rest| {
        sees_hidden
            || !rest
                .components()
                .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
    })
}

fn short_flag(arg: &str, letters: &[char]) -> bool {
    arg.starts_with('-') && !arg.starts_with("--") && arg.contains(letters)
}

fn walks_folders(program: &str, args: &[&str]) -> bool {
    // `tar x` and `tar t` read an archive, not a folder.
    let reads_archive = program.ends_with("tar")
        && args.first().is_some_and(|mode| {
            matches!(*mode, "--extract" | "--list")
                || (!mode.starts_with("--") && !mode.contains('c') && mode.contains(['x', 't']))
        });
    (TREE_READERS.contains(&program) && !reads_archive)
        || TREE_SEARCHES.contains(&program)
        || (TREE_READERS_WITH_FLAG.contains(&program)
            && args.iter().any(|a| {
                matches!(*a, "--recursive" | "--archive" | "--dereference-recursive")
                    || short_flag(a, &['r', 'R', 'a'])
            }))
        || (program == "find"
            && args
                .iter()
                .any(|a| matches!(*a, "-exec" | "-execdir" | "-ok")))
}

#[derive(Debug)]
enum GlobOutcome {
    Matches(Vec<PathBuf>),
    /// Too many matches or too slow; carries what was found so far.
    OverBudget(Vec<PathBuf>),
}

/// Existing files a glob token matches. The walk runs on its own thread with a
/// time budget so a hostile pattern cannot stall the caller.
fn expand_glob(token: &Path) -> GlobOutcome {
    let text = token.to_string_lossy().into_owned();
    if !text.contains(['*', '?', '[']) {
        return GlobOutcome::Matches(Vec::new());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok(paths) = glob::glob(&text) else {
            let _ = tx.send((Vec::new(), false));
            return;
        };
        let found: Vec<PathBuf> = paths.flatten().take(GLOB_MAX_MATCHES + 1).collect();
        let over = found.len() > GLOB_MAX_MATCHES;
        let _ = tx.send((found.into_iter().take(GLOB_MAX_MATCHES).collect(), over));
    });
    match rx.recv_timeout(glob_time_budget()) {
        Ok((found, false)) => GlobOutcome::Matches(found),
        Ok((found, true)) => GlobOutcome::OverBudget(found),
        Err(_) => GlobOutcome::OverBudget(Vec::new()),
    }
}

/// True when the pattern's literal prefix is at, above or inside a credential
/// root, or its text names something secret-looking.
fn glob_could_reach_secret(token: &Path) -> bool {
    let text = token.to_string_lossy();
    let prefix: PathBuf = token
        .components()
        .take_while(|c| !c.as_os_str().to_string_lossy().contains(['*', '?', '[']))
        .collect();
    let near_root = always_denied_roots()
        .iter()
        .any(|root| root.starts_with(&prefix) || prefix.starts_with(root));
    let lowered = text.to_lowercase();
    near_root || SECRET_NAME_HINTS.iter().any(|hint| lowered.contains(hint))
}

fn is_shell_separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            ';' | '|' | '&' | '<' | '>' | '(' | ')' | '`' | '"' | '\'' | '=' | ','
        )
}

fn resolve_token(token: &str, home: Option<&Path>, cwd: Option<&Path>) -> Option<PathBuf> {
    let expanded = expand_home(token, home);
    let path = PathBuf::from(&expanded);
    if path.is_absolute() {
        return Some(path);
    }
    // A bare word such as `status` or `build` is never a secret basename, so
    // only tokens that look like files get resolved.
    let looks_like_file = expanded.contains('/') || expanded.contains('.');
    if !looks_like_file {
        return None;
    }
    Some(match cwd {
        Some(dir) if expanded.contains('/') => dir.join(&expanded),
        _ => path,
    })
}

fn expand_home(token: &str, home: Option<&Path>) -> String {
    let Some(home) = home else {
        return token.to_string();
    };
    let home = home.to_string_lossy();
    for prefix in ["${HOME}", "$HOME", "~"] {
        if let Some(rest) = token.strip_prefix(prefix)
            && (rest.is_empty() || rest.starts_with('/'))
        {
            return format!("{home}{rest}");
        }
    }
    token.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tier(p: &str) -> Option<SecretTier> {
        classify_path(Path::new(p))
    }

    #[cfg(unix)]
    #[test]
    fn the_configured_backup_key_is_always_denied_under_both_spellings() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("backup.key");
        std::fs::write(&key, "k").unwrap();
        let link = dir.path().join("link.key");
        std::os::unix::fs::symlink(&key, &link).unwrap();
        let protected = hq_core::config::protected::ProtectedFiles {
            secret: vec![link.clone()],
            readonly: Vec::new(),
        };
        let roots = always_denied_roots_with(&protected);
        assert!(roots.contains(&link));
        assert!(roots.contains(&key.canonicalize().unwrap()));
    }

    #[test]
    fn the_github_app_key_and_record_are_denied_to_every_file_tool() {
        use hq_tools::github::app::{KEY_FILE, NEXT_FILE, RECORD_FILE};
        let roots = always_denied_roots();
        for name in [KEY_FILE, NEXT_FILE, RECORD_FILE] {
            let file = hq_tools::github::records_root().join(name);
            assert!(roots.iter().any(|r| file.starts_with(r)), "{file:?}");
        }
    }

    #[test]
    fn a_pkcs8_key_file_is_a_key() {
        assert!(tier("/srv/vault/_data/web_push_vapid.p8").is_some());
    }

    #[test]
    fn private_keys_are_always_secret_but_public_halves_are_not() {
        assert_eq!(tier("/work/deploy/id_ed25519"), Some(SecretTier::Always));
        assert_eq!(tier("id_rsa"), Some(SecretTier::Always));
        assert_eq!(tier("/work/deploy/id_ed25519.pub"), None);
    }

    #[test]
    fn home_credential_stores_are_always_secret() {
        let home = dirs::home_dir().unwrap();
        for rel in [
            ".ssh/config",
            ".config/gws/token_cache.json",
            ".aws/credentials",
            ".hq/config.yaml",
            ".hq/hq-signing.keychain-db",
            ".hq/gate/laptop.key",
            ".hq/gate_authorized_keys",
            ".hq/net/hub.key",
            ".hq/net/peers.toml",
            ".hq/tunnel/key",
            ".hq/tunnel/join.conf",
            ".hq/tunnel/maps.toml",
            ".hq/web.token",
            ".hq/run/host/operator.token",
            ".hq/run/host/host.sock",
            ".hq/run/host/agent.sock",
            ".hq/desktop/terminals/operator.token",
            ".hq/run/ssh/mux-laptop",
            ".hq/bridge/bridge.key",
            ".hq/standby-copy/vault/_data/vault.db",
            ".netrc",
        ] {
            assert_eq!(
                classify_path(&home.join(rel)),
                Some(SecretTier::Always),
                "{rel}"
            );
        }
        // The live copy of the hub moves with the config file (a phone's is not under `~/.hq`).
        let copy = hq_core::config::HqConfig::standby_copy_dir();
        assert!(always_denied_roots().contains(&copy));
    }

    #[test]
    fn helper_registry_and_browser_sign_ins_are_always_secret() {
        let home = dirs::home_dir().unwrap();
        for rel in [
            ".claude/.credentials.json",
            ".codex/auth.json",
            ".npmrc",
            ".cargo/credentials.toml",
            ".config/google-chrome/Default/Cookies",
            ".config/BraveSoftware/Brave-Browser/Default/Cookies",
            "snap/firefox/common/.mozilla/firefox/profiles.ini",
            "Library/Safari/History.db",
            ".local/share/com.vercel.cli/auth.json",
            "Library/Application Support/com.vercel.cli/auth.json",
            "Library/Keychains/login.keychain-db",
        ] {
            assert_eq!(
                tier(home.join(rel).to_str().unwrap()),
                Some(SecretTier::Always),
                "{rel}"
            );
        }
        for rel in [
            ".claude/CLAUDE.md",
            ".codex/config.toml",
            ".cargo/config.toml",
        ] {
            assert_eq!(tier(home.join(rel).to_str().unwrap()), None, "{rel}");
        }
        assert_eq!(
            tier("/repo/.npmrc"),
            None,
            "a project's own is not a sign-in"
        );
    }

    #[test]
    fn a_secret_name_in_capitals_is_the_same_file_on_a_mac() {
        assert_eq!(tier("/repo/.ENV"), Some(SecretTier::Tainted));
        assert_eq!(tier("/work/ID_RSA"), Some(SecretTier::Always));
        assert_eq!(tier("/repo/README.md"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_judged_by_what_it_points_at() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".env"), "K=v").unwrap();
        std::fs::write(dir.path().join("id_ed25519"), "k").unwrap();
        symlink(dir.path().join(".env"), dir.path().join("notes.txt")).unwrap();
        symlink(dir.path().join("id_ed25519"), dir.path().join("todo.txt")).unwrap();
        assert_eq!(
            classify_path(&dir.path().join("notes.txt")),
            Some(SecretTier::Tainted)
        );
        assert_eq!(
            classify_path(&dir.path().join("todo.txt")),
            Some(SecretTier::Always)
        );
    }

    /// The write tools make missing folders, so a path through one lands where it says.
    #[test]
    fn a_new_file_reached_through_a_missing_folder_is_judged_where_it_lands() {
        let home = dirs::home_dir().unwrap();
        for spelled in [
            "no-such-folder-here/../.ssh/authorized_keys_new",
            "./no-such-folder-here/x/../../.hq/gate/new.key",
        ] {
            assert_eq!(
                classify_path(&home.join(spelled)),
                Some(SecretTier::Always),
                "{spelled}"
            );
        }
        assert_eq!(
            classify_path(&home.join("no-such-folder-here/../notes.md")),
            None
        );
    }

    /// A program that reads everything under a folder reads the stores in it, though the command
    /// names none of them.
    #[test]
    fn walking_a_folder_above_a_store_reads_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        for rel in [".hq", ".ssh", "work/app"] {
            std::fs::create_dir_all(home.join(rel)).unwrap();
        }
        std::fs::write(home.join(".hq/config.yaml"), "key: x").unwrap();
        let stores = [home.join(".hq/config.yaml"), home.join(".ssh")];
        let swept =
            |command: &str| swept_stores(command, Some(&home), Some(Path::new("/")), &stores).len();
        for command in [
            "tar czf /tmp/x.tgz ~",
            "tar -C / -cf - ~/.hq",
            "cp -a ~/.hq /tmp/x",
            "cp -r ~/.hq/* /tmp/x",
            "grep -rn key ~",
            "rsync -a ~/ /tmp/x",
            "rg key ~/.hq",
            "rg -uu key ~",
            "cd ~ ; tar c .",
            "cd ~/work ; grep -r key ..",
            "cd ; rg --hidden key",
            "find ~ -type f -exec cat {} +",
        ] {
            assert!(swept(command) > 0, "missed: {command}");
        }
        for command in [
            "ls ~",
            "rg key ~",
            "grep key ~",
            "grep -r key ~/work",
            "cd ~ ; grep -r key work/app",
            "cp -r ~/work/app ~",
            "rsync -a ~/work/ ~/",
            "tar xzf /tmp/x.tgz -C ~",
            "tar -xf /tmp/x.tar",
            "find ~ -name '*.md'",
            "rg key",
        ] {
            assert_eq!(swept(command), 0, "stopped: {command}");
        }
    }

    #[test]
    fn proc_environ_is_always_secret() {
        assert_eq!(tier("/proc/1/environ"), Some(SecretTier::Always));
        assert_eq!(tier("/proc/self/environ"), Some(SecretTier::Always));
        assert_eq!(tier("/proc/cpuinfo"), None);
    }

    #[test]
    fn project_secrets_only_matter_once_tainted() {
        assert_eq!(tier("/repo/.env"), Some(SecretTier::Tainted));
        assert_eq!(tier("/repo/.env.production"), Some(SecretTier::Tainted));
        assert_eq!(tier("/repo/prod.env"), Some(SecretTier::Tainted));
        assert_eq!(tier("/repo/tls/server.pem"), Some(SecretTier::Tainted));
        assert_eq!(tier("/repo/.env.example"), None);
        assert_eq!(tier("/repo/src/main.rs"), None);
        assert_eq!(tier("/repo/Cargo.toml"), None);
    }

    #[test]
    fn command_tokens_expand_home_and_skip_flags() {
        let home = Path::new("/home/u");
        let cwd = Path::new("/repo");
        let tokens = path_tokens(
            "cat ~/.ssh/id_rsa && ls -la src/ $HOME/.aws",
            Some(home),
            Some(cwd),
        );
        assert!(tokens.contains(&PathBuf::from("/home/u/.ssh/id_rsa")));
        assert!(tokens.contains(&PathBuf::from("/home/u/.aws")));
        assert!(tokens.contains(&PathBuf::from("/repo/src/")));
        assert!(!tokens.iter().any(|t| t.to_string_lossy().contains("-la")));
    }

    #[test]
    fn quoted_and_redirected_paths_are_still_seen() {
        let tokens = path_tokens("base64 <'/x/.env' >\"out.txt\"", None, None);
        assert!(tokens.contains(&PathBuf::from("/x/.env")));
    }

    #[test]
    fn glob_tokens_expand_to_the_existing_files_they_match() {
        let dir = tempfile::tempdir().unwrap();
        let ssh = dir.path().join(".ssh");
        std::fs::create_dir(&ssh).unwrap();
        std::fs::write(ssh.join("id_ed25519"), "k").unwrap();
        let command = format!("cat {}/.ss?/id_*", dir.path().display());
        let tokens = path_tokens(&command, None, None);
        assert!(
            tokens
                .iter()
                .any(|t| classify_path(t) == Some(SecretTier::Always)),
            "{tokens:?}"
        );
    }

    fn key_dir(decoys: usize) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let ssh = dir.path().join(".ssh");
        std::fs::create_dir(&ssh).unwrap();
        for i in 0..decoys {
            std::fs::write(ssh.join(format!("a_decoy_{i:03}")), "x").unwrap();
        }
        std::fs::write(ssh.join("id_ed25519"), "k").unwrap();
        let pattern = format!("cat {}/.ss?/*", dir.path().display());
        (dir, pattern)
    }

    fn denied(command: &str) -> bool {
        let tokens = path_tokens(command, None, None);
        strictest_tier(tokens.iter().map(PathBuf::as_path)) == Some(SecretTier::Always)
    }

    #[test]
    fn a_decoy_flood_past_the_match_cap_still_denies_a_key_pattern() {
        let (_dir, pattern) = key_dir(GLOB_MAX_MATCHES + 40);
        assert!(denied(&pattern));
    }

    #[test]
    fn a_deep_wildcard_pattern_terminates_quickly() {
        let start = std::time::Instant::now();
        let _ = path_tokens("ls /*/*/*/*/*/*/*/*/*/*/x", None, None);
        let _ = path_tokens("ls /**/*.pem", None, None);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );
    }

    /// A temporary directory whose random name holds no secret-name hint: an over-budget glob
    /// under `.tmpKeY3a1` is denied by design, which would make a harmless-glob test flaky.
    fn hint_free_tempdir() -> tempfile::TempDir {
        loop {
            let dir = tempfile::tempdir().unwrap();
            let lowered = dir.path().to_string_lossy().to_lowercase();
            if !SECRET_NAME_HINTS.iter().any(|hint| lowered.contains(hint)) {
                return dir;
            }
        }
    }

    #[test]
    fn a_large_harmless_glob_is_not_denied() {
        let dir = hint_free_tempdir();
        for i in 0..(GLOB_MAX_MATCHES + 10) {
            std::fs::write(dir.path().join(format!("f{i:03}.txt")), "x").unwrap();
        }
        let command = format!("wc -l {}/f*.txt", dir.path().display());
        assert!(!denied(&command));
    }
}
