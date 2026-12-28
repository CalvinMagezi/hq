//! A vault file named in a call to a connected tool.
//!
//! An agent cannot retype a file into a tool call, so where the tool wants the file's bytes the
//! agent writes `{"$hq_file": "Notebooks/Reports/summary.pdf"}` and HQ puts them there, as
//! base64. The owner's card names the file and binds its hash (`card`); an approved call also
//! carries the hash as `$sha256`, and HQ sends those bytes or none.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// The key that stands for a file's bytes.
pub const REF: &str = "$hq_file";
/// Beside [`REF`]: the only bytes this call may send. It can only narrow what is sent.
pub const PIN: &str = "$sha256";

/// The largest file sent this way, and the most one call may carry.
const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_CALL_BYTES: u64 = 25 * 1024 * 1024;
const MAX_FILES: usize = 10;

/// A file a call names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ref {
    pub path: String,
    pub pin: Option<String>,
}

/// A file read from the vault.
#[derive(Debug, Clone)]
pub struct Opened {
    /// The path as the call spelled it.
    pub asked: String,
    /// Vault-relative, symlinks followed.
    pub path: String,
    /// The last part of the path.
    pub name: String,
    pub bytes: Vec<u8>,
    pub sha256: String,
}

fn as_ref(map: &Map<String, Value>) -> Result<Ref> {
    let path = map.get(REF).and_then(Value::as_str).map(str::trim);
    let pin = map.get(PIN);
    let extra = map.keys().any(|k| k != REF && k != PIN);
    match path {
        Some(path) if !path.is_empty() && !extra && pin.is_none_or(Value::is_string) => Ok(Ref {
            path: path.to_string(),
            pin: pin.and_then(Value::as_str).map(str::to_string),
        }),
        _ => bail!("{{\"{REF}\": \"<vault path>\"}} holds the path and nothing else"),
    }
}

/// Every file `args` names, in the order they stand.
pub fn refs(args: &Value) -> Result<Vec<Ref>> {
    fn walk(v: &Value, out: &mut Vec<Ref>) -> Result<()> {
        match v {
            Value::Object(map) if map.contains_key(REF) => out.push(as_ref(map)?),
            Value::Object(map) => {
                for v in map.values() {
                    walk(v, out)?;
                }
            }
            Value::Array(all) => {
                for v in all {
                    walk(v, out)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(args, &mut out)?;
    if out.len() > MAX_FILES {
        bail!("at most {MAX_FILES} files go in one call");
    }
    Ok(out)
}

/// Where `raw` leads: inside the vault, not hidden and not one of HQ's private folders. Returns
/// the full path and the vault-relative one, symlinks followed. Nothing is read.
pub fn locate(vault: &Path, raw: &str) -> Result<(PathBuf, String)> {
    if raw.chars().any(char::is_control) {
        bail!("a file path holds no line breaks or control characters");
    }
    let full = crate::look_at_image::resolve(vault, raw)?;
    let root = vault.canonicalize().context("the vault is not reachable")?;
    let inner = full
        .strip_prefix(&root)
        .map_err(|_| anyhow!("{raw} is outside the vault"))?;
    let hidden = inner
        .components()
        .any(|c| c.as_os_str().to_string_lossy().starts_with(['.', '_']));
    if hidden {
        bail!("{raw} is in a folder HQ does not send from");
    }
    let path = inner.to_string_lossy().replace('\\', "/");
    if path.chars().any(char::is_control) {
        bail!("{raw} has a name HQ cannot show on a card");
    }
    Ok((full, path))
}

/// The file at `raw`, read.
pub fn open(vault: &Path, raw: &str) -> Result<Opened> {
    let (full, path) = locate(vault, raw)?;
    let size = std::fs::metadata(&full)?.len();
    if size > MAX_FILE_BYTES {
        bail!(
            "{path} is {} MB; HQ sends files up to {} MB",
            size >> 20,
            MAX_FILE_BYTES >> 20
        );
    }
    let bytes = std::fs::read(&full).with_context(|| format!("could not read {path}"))?;
    let name = path.rsplit('/').next().unwrap_or(&path).to_string();
    Ok(Opened {
        asked: raw.to_string(),
        sha256: hex::encode(Sha256::digest(&bytes)),
        path,
        name,
        bytes,
    })
}

/// `args` with each named file's base64 in its place, and the files. A pinned file that no longer
/// holds those bytes stops the call.
pub fn fill_in(vault: &Path, args: &Value) -> Result<(Value, Vec<Opened>)> {
    refs(args)?;
    fn walk(vault: &Path, v: &Value, out: &mut Vec<Opened>) -> Result<Value> {
        Ok(match v {
            Value::Object(map) if map.contains_key(REF) => {
                let want = as_ref(map)?;
                let file = open(vault, &want.path)?;
                if want.pin.as_ref().is_some_and(|p| *p != file.sha256) {
                    bail!(
                        "{} changed after the owner approved it, so nothing was sent. Call \
                         again to ask about the file as it is now.",
                        file.path
                    );
                }
                let text = STANDARD.encode(&file.bytes);
                out.push(file);
                let total: u64 = out.iter().map(|f| f.bytes.len() as u64).sum();
                if total > MAX_CALL_BYTES {
                    bail!("one call carries at most {} MB", MAX_CALL_BYTES >> 20);
                }
                Value::String(text)
            }
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(k, v)| Ok((k.clone(), walk(vault, v, out)?)))
                    .collect::<Result<_>>()?,
            ),
            Value::Array(all) => Value::Array(
                all.iter()
                    .map(|v| walk(vault, v, out))
                    .collect::<Result<_>>()?,
            ),
            other => other.clone(),
        })
    }
    let mut files = Vec::new();
    let filled = walk(vault, args, &mut files)?;
    Ok((filled, files))
}

/// `args` with each named file held to the hash in `hashes`, keyed by the path the call spells.
pub fn pin(args: &Value, hashes: &HashMap<String, String>) -> Value {
    match args {
        Value::Object(map) if map.contains_key(REF) => {
            let mut map = map.clone();
            let path = map.get(REF).and_then(Value::as_str).map(str::trim);
            if let Some(hash) = path.and_then(|p| hashes.get(p)) {
                map.insert(PIN.into(), Value::String(hash.clone()));
            }
            Value::Object(map)
        }
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), pin(v, hashes)))
                .collect(),
        ),
        Value::Array(all) => Value::Array(all.iter().map(|v| pin(v, hashes)).collect()),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn vault() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        std::fs::create_dir_all(dir.path().join("_data")).unwrap();
        std::fs::write(dir.path().join("Notebooks/plan.txt"), "seeds first").unwrap();
        std::fs::write(dir.path().join("_data/vault.db"), "rows").unwrap();
        dir
    }

    #[test]
    fn a_named_file_takes_its_place_as_base64() {
        let dir = vault();
        let args = json!({"attachments": [
            {"fileName": "plan.txt", "content": {REF: "Notebooks/plan.txt"}}
        ]});
        let (filled, files) = fill_in(dir.path(), &args).unwrap();
        assert_eq!(filled["attachments"][0]["content"], "c2VlZHMgZmlyc3Q=");
        assert_eq!(files[0].path, "Notebooks/plan.txt");
    }

    #[test]
    fn private_hidden_and_outside_files_are_never_read() {
        let dir = vault();
        std::fs::write(dir.path().join("Notebooks/.env"), "k=v").unwrap();
        for path in [
            "_data/vault.db",
            "Notebooks/../_data/vault.db",
            "../outside",
            "/etc/hostname",
            "Notebooks/.env",
        ] {
            assert!(open(dir.path(), path).is_err(), "{path}");
        }
        #[cfg(unix)]
        {
            let link = dir.path().join("Notebooks/innocent.db");
            std::os::unix::fs::symlink(dir.path().join("_data/vault.db"), link).unwrap();
            assert!(open(dir.path(), "Notebooks/innocent.db").is_err());
        }
    }

    #[test]
    fn a_pinned_file_that_changed_is_not_sent() {
        let dir = vault();
        let args = json!({"content": {REF: "Notebooks/plan.txt"}});
        let hash = open(dir.path(), "Notebooks/plan.txt").unwrap().sha256;
        let pinned = pin(&args, &[("Notebooks/plan.txt".to_string(), hash)].into());
        assert!(fill_in(dir.path(), &pinned).is_ok());
        std::fs::write(dir.path().join("Notebooks/plan.txt"), "swapped").unwrap();
        let why = fill_in(dir.path(), &pinned).unwrap_err().to_string();
        assert!(why.contains("changed after the owner approved"), "{why}");
    }

    #[test]
    fn a_reference_holds_only_the_path() {
        for bad in [
            json!({REF: ""}),
            json!({REF: 3}),
            json!({REF: "a", "content": "b"}),
        ] {
            assert!(refs(&bad).is_err(), "{bad}");
        }
    }
}
