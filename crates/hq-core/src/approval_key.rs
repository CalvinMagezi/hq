//! Per-install secret that signs owner approvals, kept outside the vault and
//! the database so a database write alone cannot forge one.

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

const KEY_FILE: &str = "approval.key";
const KEY_BYTES: usize = 32;
const HMAC_BLOCK: usize = 64;

/// `<config dir>/approval.key`, next to the HQ config file.
///
/// A cargo test binary never gets the real install key: with no explicit `HQ_CONFIG_PATH`, it
/// gets a throwaway key in the system temp directory instead (see [`resolve_key_path`]). So a
/// test run cannot read, create or print the key that signs this machine's real approvals, and
/// does not depend on what `HOME` holds.
pub fn key_path() -> PathBuf {
    resolve_key_path(
        crate::config::HqConfig::explicit_config_path().is_some(),
        std::env::current_exe().ok().as_deref(),
        &std::env::temp_dir(),
        crate::config::HqConfig::config_file_path(),
    )
}

/// Where the key lives. `config` is the config file the install uses. A binary that cargo built
/// for tests sits in a `deps` folder; when it was not pointed at a config file on purpose
/// (`config_set`), its key is a throwaway one under `temp`. The name carries the user so two
/// accounts on one machine never share a file.
fn resolve_key_path(
    config_set: bool,
    exe: Option<&std::path::Path>,
    temp: &std::path::Path,
    config: PathBuf,
) -> PathBuf {
    let is_test_binary = exe
        .and_then(|e| e.parent())
        .and_then(|d| d.file_name())
        .is_some_and(|n| n == "deps");
    if is_test_binary && !config_set {
        let user = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
        let user: String = user
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        return temp.join(format!("hq-test-approval-{user}")).join(KEY_FILE);
    }
    config
        .parent()
        .map(PathBuf::from)
        .unwrap_or_default()
        .join(KEY_FILE)
}

/// Reads the key, creating it (mode 0600, exclusive create) on first use.
pub fn load_or_create_key() -> Result<Vec<u8>> {
    load_or_create_key_at(&key_path())
}

pub fn load_or_create_key_at(path: &std::path::Path) -> Result<Vec<u8>> {
    use std::io::Write;
    match read_valid_key(path) {
        Ok(Some(key)) => return Ok(key),
        Ok(None) => {}
        Err(e) => return Err(e),
    }
    std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new(".")))?;
    let key: Vec<u8> = (0..KEY_BYTES).map(|_| rand::random::<u8>()).collect();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Ok(mut file) => {
            file.write_all(&key).context("write approval key")?;
            Ok(key)
        }
        // Another process created it first; use theirs, held to the same checks.
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => read_valid_key(path)?
            .ok_or_else(|| anyhow::anyhow!("approval key vanished after it was created")),
        Err(e) => Err(e).context("create approval key"),
    }
}

/// `Ok(None)` only when the file does not exist. A short, empty or group/world-accessible key
/// is an error, never replaced and never used: a signing key that fails open would let anyone
/// who can write the file mint approvals.
fn read_valid_key(path: &std::path::Path) -> Result<Option<Vec<u8>>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).context("read approval key"),
    };
    anyhow::ensure!(
        bytes.len() >= KEY_BYTES,
        "approval key {} is {} bytes, need at least {KEY_BYTES}; delete it to mint a new one",
        path.display(),
        bytes.len()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)?.permissions().mode();
        anyhow::ensure!(
            mode & 0o077 == 0,
            "approval key {} is readable by others (mode {:o}); chmod 600 it",
            path.display(),
            mode & 0o777
        );
    }
    Ok(Some(bytes))
}

/// HMAC-SHA256 as lowercase hex.
pub fn hmac_hex(key: &[u8], message: &str) -> String {
    hex::encode(hmac_sha256(key, message.as_bytes()))
}

/// HMAC-SHA256 (RFC 2104) of a byte message.
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; HMAC_BLOCK];
    if key.len() > HMAC_BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.map(|b| b ^ byte);
    let mut inner = Sha256::new();
    inner.update(pad(0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(pad(0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

pub fn verify_hex(key: &[u8], message: &str, mac: &str) -> bool {
    crate::pairing::constant_time_eq(hmac_hex(key, message).as_bytes(), mac.as_bytes())
}

/// Signs `engaged` approval of one value item under its dedup key, so an approval cannot be
/// moved to another key (a gated call's tool and arguments) by rewriting the row. The id is
/// length-prefixed so no id and key pair can collide with another.
pub fn value_approval_message(item_id: &str, dedup_key: Option<&str>) -> String {
    let dedup_key = dedup_key.unwrap_or_default();
    format!("value-approval|{}:{item_id}|{dedup_key}", item_id.len())
}

/// Signs the owner's approval of one self-update run at a given artifact.
pub fn self_update_message(run_id: i64, tree: &str, binary_sha256: &str) -> String {
    format!("self-update|{run_id}|{tree}|{binary_sha256}")
}

/// Keys the runtime adds to a call's arguments start with this; they never count toward the
/// arguments' digest, so a caller's copy cannot change which approval a call matches.
pub const RUNTIME_ARG_PREFIX: &str = "_hq_";

/// SHA-256 of a call's arguments with their keys sorted and the runtime's `_hq_*` keys left
/// out, so the same call always matches the same approval and any change needs a new one.
pub fn args_digest(args: &serde_json::Value) -> String {
    let args = match args {
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.iter()
                .filter(|(k, _)| !k.starts_with(RUNTIME_ARG_PREFIX))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        other => other.clone(),
    };
    hex::encode(Sha256::digest(canonical_json(&args).as_bytes()))
}

/// JSON with every object's keys sorted, so equal arguments always serialize the same.
pub fn canonical_json(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .map(|k| {
                    format!(
                        "{}:{}",
                        serde_json::Value::from(k.as_str()),
                        canonical_json(&map[k])
                    )
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        serde_json::Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", parts.join(","))
        }
        other => other.to_string(),
    }
}

/// SHA-256 of a file as lowercase hex.
pub fn file_sha256(path: &std::path::Path) -> Result<String> {
    let mut file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    reader_sha256(&mut file)
}

/// SHA-256 of everything left in `reader`, as lowercase hex.
pub fn reader_sha256(reader: &mut impl std::io::Read) -> Result<String> {
    let mut hasher = Sha256::new();
    std::io::copy(reader, &mut hasher)?;
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_digest_ignores_key_order_and_runtime_keys_but_not_values() {
        let a = serde_json::json!({"x": {"b": 1, "a": [{"d": 1, "c": 2}]}, "_hq_caller": "s1"});
        let b = serde_json::json!({"x": {"a": [{"c": 2, "d": 1}], "b": 1}, "_hq_caller": "s2"});
        assert_eq!(args_digest(&a), args_digest(&b));
        let changed = serde_json::json!({"x": {"a": [{"c": 2, "d": 1}], "b": 2}});
        assert_ne!(args_digest(&a), args_digest(&changed));
    }

    #[test]
    fn hmac_matches_rfc4231_case_2() {
        assert_eq!(
            hmac_hex(b"Jefe", "what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn key_is_created_once_private_and_reused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/approval.key");
        let first = load_or_create_key_at(&path).unwrap();
        assert_eq!(first.len(), KEY_BYTES);
        assert_eq!(first, load_or_create_key_at(&path).unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn a_short_or_empty_key_file_is_refused_not_used() {
        let dir = tempfile::tempdir().unwrap();
        for bytes in [&b""[..], &b"short"[..], &[7u8; KEY_BYTES - 1][..]] {
            let path = dir.path().join("approval.key");
            std::fs::write(&path, bytes).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
            }
            assert!(
                load_or_create_key_at(&path).is_err(),
                "{} bytes",
                bytes.len()
            );
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "never overwritten");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_group_or_world_readable_key_file_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("approval.key");
        std::fs::write(&path, [9u8; KEY_BYTES]).unwrap();
        for mode in [0o644, 0o640, 0o604, 0o660] {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            assert!(load_or_create_key_at(&path).is_err(), "mode {mode:o}");
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(load_or_create_key_at(&path).unwrap(), vec![9u8; KEY_BYTES]);
    }

    #[test]
    fn a_test_binary_never_resolves_to_the_install_key() {
        use std::path::Path;
        let home_config = PathBuf::from("/home/me/.hq/config.yaml");
        let temp = Path::new("/tmp");
        let test_exe = Path::new("/work/hq/target/debug/deps/hq_db-1a2b3c");
        let key = resolve_key_path(false, Some(test_exe), temp, home_config.clone());
        assert!(key.starts_with("/tmp"), "{key:?}");
        assert!(!key.starts_with("/home/me"), "{key:?}");
        assert_eq!(key.file_name().unwrap(), KEY_FILE);
    }

    #[test]
    fn a_real_binary_or_an_explicit_config_keeps_the_key_beside_the_config() {
        use std::path::Path;
        let home_config = PathBuf::from("/home/me/.hq/config.yaml");
        let temp = Path::new("/tmp");
        let want = PathBuf::from("/home/me/.hq/approval.key");
        let installed = Path::new("/usr/local/bin/hq");
        assert_eq!(
            resolve_key_path(false, Some(installed), temp, home_config.clone()),
            want
        );
        assert_eq!(
            resolve_key_path(false, None, temp, home_config.clone()),
            want
        );
        // A test that points `HQ_CONFIG_PATH` at its own folder gets the key beside that file.
        let test_exe = Path::new("/work/hq/target/debug/deps/hq_db-1a2b3c");
        let own = PathBuf::from("/tmp/case/config.yaml");
        assert_eq!(
            resolve_key_path(true, Some(test_exe), temp, own),
            PathBuf::from("/tmp/case/approval.key")
        );
    }

    #[test]
    fn signing_in_a_test_process_works_without_a_home_key() {
        // This process is a test binary, so the key is the throwaway one, made on first use.
        let path = key_path();
        assert!(
            !path.starts_with(crate::config::HqConfig::hq_dir()),
            "a test must not use {path:?}"
        );
        let key = load_or_create_key().unwrap();
        let message = value_approval_message("item-1", Some("dedup"));
        let mac = hmac_hex(&key, &message);
        assert!(verify_hex(&key, &message, &mac));
        assert_eq!(key, load_or_create_key().unwrap());
    }

    #[test]
    fn verify_rejects_wrong_key_message_or_mac() {
        let mac = hmac_hex(b"k1", "m");
        assert!(verify_hex(b"k1", "m", &mac));
        assert!(!verify_hex(b"k2", "m", &mac));
        assert!(!verify_hex(b"k1", "other", &mac));
        assert!(!verify_hex(b"k1", "m", ""));
    }
}
