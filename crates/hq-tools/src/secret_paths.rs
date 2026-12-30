//! Which files hold credentials: the one list every reader goes by. The chat's governance, the
//! shell sandbox and the tools that read a file by path all judge with [`classify_path`], so no
//! door opens a file another one refuses.

use std::path::{Component, Path, PathBuf};

use hq_tool_api::util::resolve_for_check;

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
pub const HOME_SECRET_PATHS: &[&str] = &[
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
    // The live copy of the hub's vault and database a standby machine keeps: an agent here would
    // read through it what the hub only tells it under its own rules.
    ".hq/standby-copy",
    // The Lockbox, and on Linux the key that opens it.
    ".hq/lockbox",
    ".hq/secrets",
    ".hq/wallet.enc",
    ".hq/seed.enc",
    ".hq/secret.key",
    // The pairing code of a browser on the loopback link: whoever holds it can pose as the browser.
    ".hq/browser-pairing.key",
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
    ".local/share/com.vercel.cli",
    "Library/Application Support/com.vercel.cli",
    ".terraform.d/credentials.tfrc.json",
    ".vault-token",
    ".pgpass",
    ".my.cnf",
    ".android/adbkey",
    // Password stores. The browsers' cookies and saved passwords are in `BROWSER_DATA_DIRS`.
    ".password-store",
    ".local/share/keyrings",
    "Library/Keychains",
];

/// Every home-relative store: [`HOME_SECRET_PATHS`], and the browser folders no helper sees.
fn home_secrets() -> impl Iterator<Item = &'static str> {
    HOME_SECRET_PATHS
        .iter()
        .chain(hq_core::grants::BROWSER_DATA_DIRS)
        .copied()
}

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
    let resolved = resolve_for_check(path);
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
/// the chat's path rules. The sandbox does not mask these, so the
/// `gws` and `gh` CLIs keep working from bash.
pub fn always_denied_roots() -> Vec<PathBuf> {
    always_denied_roots_with(&hq_core::config::protected::registered())
}

pub fn always_denied_roots_with(
    protected: &hq_core::config::protected::ProtectedFiles,
) -> Vec<PathBuf> {
    let home = dirs::home_dir();
    let mut roots: Vec<PathBuf> = match &home {
        Some(home) => home_secrets().map(|rel| home.join(rel)).collect(),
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
    // The ChatGPT and Copilot sign-ins are beside the config, wherever that is.
    roots.extend(
        hq_core::config::SIGN_IN_FILES
            .iter()
            .map(|f| hq_core::config::HqConfig::config_file_path().with_file_name(f)),
    );
    // A standby's copy of the hub. It is beside the config, so on a phone the `.hq/standby-copy`
    // entry above does not reach it.
    roots.push(hq_core::config::HqConfig::standby_copy_dir());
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
    roots.push(github_records_root());
    roots
}

/// Where the GitHub tools keep each checkout's records and the app's key.
pub fn github_records_root() -> PathBuf {
    hq_core::config::HqConfig::hq_dir().join("github")
}

/// Whether `path` is one of HQ's own: its config and keys, its host's tokens, the Google sign-ins it
/// works with, another process's environment. What is left of [`SecretTier::Always`] are the owner's
/// own logins, which their Skip permissions switch opens (`docs/security/SKIP_PERMISSIONS.md`).
pub fn is_hqs_own(path: &Path) -> bool {
    let resolved = resolve_for_check(path);
    if is_proc_environ(path) || is_proc_environ(&resolved) {
        return true;
    }
    let logins: Vec<PathBuf> = dirs::home_dir()
        .map(|home| {
            home_secrets()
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
    name.starts_with(config_name.as_ref()) || hq_core::config::holds_secrets_beside_config(name)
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
