//! Classifies filesystem paths as credential material, for the read tools'
//! argument check and for the text of bash commands.

use std::path::{Component, Path, PathBuf};

/// How sensitive a path is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretTier {
    /// Credential stores and HQ's own keys. Denied in every session.
    Always,
    /// Project-level secrets (`.env`, `*.pem`) that coding work sometimes
    /// needs. Denied only once untrusted content has entered the session.
    Tainted,
}

/// Home-relative credential stores. hq reaches what lives in them through
/// dedicated code paths (provider construction from config), never through a
/// generic read tool, so denying them costs no legitimate functionality.
pub(crate) const HOME_SECRET_PATHS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".config/gcloud",
    ".config/gws",
    ".config/gh/hosts.yml",
    ".docker/config.json",
    ".kube/config",
    ".netrc",
    ".git-credentials",
    ".hq/config.yaml",
    // The owner's web sign-in that `hq web` mints for an open bind.
    ".hq/web.token",
    // The phone folder: the APK staged for an install, screenshots, and the audit log.
    ".hq/phone",
    // The built-in host's operator token and sockets, and the ssh multiplex sockets: either one
    // starts processes outside every sandbox.
    ".hq/run",
    // The desktop app's terminals host does the same, and it starts them with no sandbox.
    ".hq/desktop/terminals",
    // This device's pairing identity: whoever holds it is this device to every paired machine.
    ".hq/bridge",
    // The Lockbox, and on Linux the key that opens it.
    ".hq/lockbox",
    ".hq/secrets",
    ".hq/wallet.enc",
    ".hq/seed.enc",
    ".hq/secret.key",
    // The macOS code-signing keychains: an empty password protects them, so reading the file
    // gives away a key that signs as HQ.
    ".hq/hq-signing.keychain-db",
    ".hq/signing.keychain",
    ".hq/gate",
    ".hq/gate_authorized_keys",
    // `hq net` keeps the hub's private key and the devices' preshared keys here, and the userspace
    // tunnel keeps its private key, its join text (a preshared key) and the maps that decide which
    // local ports the plane can reach.
    ".hq/net",
    ".hq/tunnel",
    ".herenow/credentials",
    // The coding helpers' own sign-ins. They read these themselves; HQ never needs to.
    ".claude/.credentials.json",
    ".codex/auth.json",
    ".gemini/oauth_creds.json",
    ".qwen/oauth_creds.json",
    ".local/share/opencode/auth.json",
    ".config/github-copilot",
    // Registry, cloud and database sign-ins.
    ".npmrc",
    ".pypirc",
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".azure",
    ".config/rclone",
    ".terraform.d/credentials.tfrc.json",
    ".vault-token",
    ".pgpass",
    ".my.cnf",
    ".android/adbkey",
    // Password stores, and the browsers' cookies and saved passwords.
    ".password-store",
    ".local/share/keyrings",
    ".config/google-chrome",
    ".config/chromium",
    ".mozilla",
    "Library/Keychains",
    "Library/Cookies",
    "Library/Application Support/Google/Chrome",
    "Library/Application Support/Firefox",
];

/// OpenSSH private key basenames. A trailing `.pub` is public and allowed.
const PRIVATE_KEY_PREFIXES: &[&str] = &["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"];

/// Extensions of files that usually carry keys or certificates.
// `p8` is PKCS#8, the form HQ keeps its Web Push signing key in.
const KEY_EXTENSIONS: &[&str] = &["pem", "key", "p8", "p12", "pfx", "keystore", "jks"];

/// `.env.<suffix>` templates that hold placeholders, not secrets.
const ENV_TEMPLATE_SUFFIXES: &[&str] = &["example", "sample", "template", "dist", "defaults"];

/// Basenames that are secret stores regardless of where they live.
const SECRET_BASENAMES: &[&str] = &["credentials.json", "secrets.json", "secrets.yaml"];

/// Classify one path. `path` should already be absolute where possible;
/// relative paths are still checked by basename. A link is judged by what it is called and by what
/// it points at, whichever is stricter.
pub fn classify_path(path: &Path) -> Option<SecretTier> {
    let resolved = super::paths::resolve_for_check(path);
    if is_proc_environ(path) || is_always_secret_location(path, &resolved) {
        return Some(SecretTier::Always);
    }
    let names = || {
        [path, resolved.as_path()]
            .into_iter()
            .filter_map(|p| p.file_name()?.to_str())
            // macOS and Windows open `.ENV` as `.env`.
            .map(str::to_ascii_lowercase)
    };
    if names().any(|n| is_private_key_name(&n)) {
        return Some(SecretTier::Always);
    }
    names()
        .any(|n| is_project_secret_name(&n))
        .then_some(SecretTier::Tainted)
}

/// The strictest tier any path in `paths` falls into.
pub fn strictest_tier<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Option<SecretTier> {
    let mut found = None;
    for path in paths {
        match classify_path(path) {
            Some(SecretTier::Always) => return Some(SecretTier::Always),
            Some(SecretTier::Tainted) => found = Some(SecretTier::Tainted),
            None => {}
        }
    }
    found
}

/// Where `gws` keeps its OAuth client secret and tokens when relocated.
const GWS_CONFIG_DIR_ENV: &str = "GOOGLE_WORKSPACE_CLI_CONFIG_DIR";

/// Absolute roots that are always denied: home credential stores, the gws
/// token store, and the active HQ config file. Also consumed by
/// `paths::sensitive_denied_paths`. The sandbox does not mask these, so the
/// `gws` and `gh` CLIs keep working from bash.
pub fn always_denied_roots() -> Vec<PathBuf> {
    always_denied_roots_with(&hq_core::config::protected::registered())
}

fn always_denied_roots_with(
    protected: &hq_core::config::protected::ProtectedFiles,
) -> Vec<PathBuf> {
    let home = dirs::home_dir();
    let mut roots: Vec<PathBuf> = match &home {
        Some(home) => HOME_SECRET_PATHS.iter().map(|rel| home.join(rel)).collect(),
        None => Vec::new(),
    };
    let gws_dir = std::env::var_os(GWS_CONFIG_DIR_ENV)
        .filter(|d| !d.is_empty())
        .map(PathBuf::from);
    // A misconfigured value such as HOME itself would deny every file.
    if let Some(dir) = gws_dir.filter(|d| !home.as_ref().is_some_and(|h| h.starts_with(d))) {
        roots.push(dir);
    }
    // A company's or an intake account's own gws folder holds that account's tokens.
    if let Ok(config) = hq_core::config::HqConfig::load_cached() {
        let intake = config.intake.parsed();
        for dir in config
            .companies
            .iter()
            .filter_map(|c| c.gws_config_dir())
            .chain(intake.iter().filter_map(|a| a.local_dir()))
        {
            if !home.as_ref().is_some_and(|h| h.starts_with(&dir)) {
                roots.push(dir);
            }
        }
    }
    roots.push(hq_core::config::HqConfig::config_read_path());
    roots.push(hq_core::config::HqConfig::config_file_path());
    roots.push(hq_core::approval_key::key_path());
    // `HQ_HOST_DIR` can move the host's directory out of `~/.hq/run`. As with the gws dir, a value
    // that holds HOME would deny every file.
    let host_dir = hq_core::config::native_host_dir();
    if !home.as_ref().is_some_and(|h| h.starts_with(&host_dir)) {
        roots.push(host_dir);
    }
    // Key files the config names (the backup key): they open archives that may hold the config.
    for file in &protected.secret {
        if let Ok(canonical) = file.canonicalize() {
            roots.push(canonical);
        }
        roots.push(file.clone());
    }
    // github_write checks its own pushes against these records; a worker must not rewrite them.
    roots.push(hq_tools::github::records_root());
    roots
}

/// Whether `path` is one of HQ's own: its config and keys, its host's tokens, the Google sign-ins it
/// works with, another process's environment. What is left of [`SecretTier::Always`] are the owner's
/// own logins, which their Skip permissions switch opens (`skip_permissions.rs`).
pub(super) fn is_hqs_own(path: &Path) -> bool {
    let resolved = super::paths::resolve_for_check(path);
    if is_proc_environ(path) || is_proc_environ(&resolved) {
        return true;
    }
    let logins: Vec<PathBuf> = dirs::home_dir()
        .map(|home| {
            HOME_SECRET_PATHS
                .iter()
                .filter(|rel| !rel.starts_with(".hq/") && !rel.starts_with(".config/gws"))
                .map(|rel| home.join(rel))
                .collect()
        })
        .unwrap_or_default();
    [path, resolved.as_path()].into_iter().any(|p| {
        always_denied_roots()
            .iter()
            .any(|root| !logins.contains(root) && p.starts_with(root))
            || is_gws_account_dir(p)
            || is_hq_config_sibling(p)
    })
}

fn is_always_secret_location(path: &Path, resolved: &Path) -> bool {
    if always_denied_roots()
        .iter()
        .any(|root| resolved.starts_with(root) || path.starts_with(root))
    {
        return true;
    }
    is_gws_account_dir(resolved)
        || is_gws_account_dir(path)
        || is_hq_config_sibling(resolved)
        || is_hq_config_sibling(path)
}

/// A second Google account kept beside gws's own folder (`~/.config/gws-work`).
fn is_gws_account_dir(path: &Path) -> bool {
    let Some(config) = dirs::home_dir().map(|h| h.join(".config")) else {
        return false;
    };
    path.strip_prefix(config).is_ok_and(|rest| {
        rest.components()
            .next()
            .and_then(|c| c.as_os_str().to_str())
            .is_some_and(|first| first.starts_with("gws-"))
    })
}

/// Backups of the HQ config (`config.yaml.bak-*`) and `*.env` files next to
/// it hold the same keys. A server installed with `deploy/install.sh` keeps its env files in
/// root-only `/etc/hq` instead; older installs still have them beside `/opt/hq/config.yaml`.
fn is_hq_config_sibling(path: &Path) -> bool {
    let config = hq_core::config::HqConfig::config_read_path();
    let (Some(config_dir), Some(config_name)) = (config.parent(), config.file_name()) else {
        return false;
    };
    if path.parent() != Some(config_dir) {
        return false;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let config_name = config_name.to_string_lossy();
    name.starts_with(config_name.as_ref()) || name.ends_with(".env")
}

fn is_proc_environ(path: &Path) -> bool {
    let parts: Vec<Component> = path.components().collect();
    let is_proc = parts
        .iter()
        .any(|c| matches!(c, Component::Normal(s) if *s == "proc"));
    is_proc && path.file_name().is_some_and(|n| n == "environ")
}

fn is_private_key_name(name: &str) -> bool {
    PRIVATE_KEY_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix) && !name.ends_with(".pub"))
}

fn is_project_secret_name(name: &str) -> bool {
    if SECRET_BASENAMES.contains(&name) {
        return true;
    }
    if name == ".env" || name.ends_with(".env") {
        return true;
    }
    if let Some(suffix) = name.strip_prefix(".env.") {
        return !ENV_TEMPLATE_SUFFIXES.contains(&suffix);
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => KEY_EXTENSIONS.contains(&ext),
        _ => false,
    }
}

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
        use hq_tools::github::app::{KEY_FILE, RECORD_FILE};
        let roots = always_denied_roots();
        for name in [KEY_FILE, RECORD_FILE] {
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
            ".netrc",
        ] {
            assert_eq!(
                classify_path(&home.join(rel)),
                Some(SecretTier::Always),
                "{rel}"
            );
        }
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
