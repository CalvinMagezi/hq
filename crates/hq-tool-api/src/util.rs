//! Shared utility functions used across hq-tools modules.

use serde_json::Value;
use std::path::{Component, Path, PathBuf};

/// Reads a string argument, defaulting to `""` when absent or not a string.
pub fn arg_str(args: &Value, key: &str) -> String {
    args.get(key)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string()
}

/// Reads an array-of-strings argument, skipping non-strings; empty when absent.
pub fn arg_str_list(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Rejects `rel` if, once joined to `vault_path`, it leads outside the vault: through `..`, or
/// through a link, also when the file itself is not there yet. This is defense in depth beside
/// (not a replacement for) string-level checks like rejecting `..` or absolute paths.
pub fn assert_within_vault(vault_path: &Path, rel: &str) -> anyhow::Result<()> {
    let candidate = vault_path.join(rel);
    // A link to nothing would be written through, to wherever it points.
    let dangling = !candidate.exists() && candidate.symlink_metadata().is_ok();
    if dangling || !resolve_for_check(&candidate).starts_with(resolve_for_check(vault_path)) {
        anyhow::bail!("path escapes the vault: {}", rel);
    }
    Ok(())
}

/// Where `path` really points, for a policy check: the deepest ancestor that exists is resolved
/// through every symlink, and the rest is appended with `.` and `..` applied lexically. Parts that
/// do not exist cannot be links, so this is exact, unlike falling back to the raw path, which let
/// `<allowed>/../secret` or a linked parent through for a file that does not exist yet.
pub fn resolve_for_check(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    let components: Vec<Component> = absolute.components().collect();
    for split in (0..=components.len()).rev() {
        let head: PathBuf = components[..split].iter().collect();
        let Ok(mut resolved) = head.canonicalize() else {
            continue;
        };
        for part in &components[split..] {
            match part {
                Component::ParentDir => {
                    resolved.pop();
                }
                Component::Normal(name) => resolved.push(name),
                _ => {}
            }
        }
        return resolved;
    }
    absolute
}

/// Resolves `.`/`..` components without touching the filesystem (unlike
/// `canonicalize`, which requires the path to exist).
pub fn lexically_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// An error as the model should read it: what was being done, then why it failed. Printing an error
/// plainly gives only the first part, so "reading note: a.md" never said there is no such note. A
/// reason already said is not repeated, and one that names a web address is left out, since the
/// address of a failed request can hold a key.
pub fn error_text(error: &anyhow::Error) -> String {
    let mut said = error.to_string();
    for cause in error.chain().skip(1).map(ToString::to_string) {
        if !cause.is_empty() && !said.contains(&cause) && !cause.contains("://") {
            said.push_str(": ");
            said.push_str(&cause);
        }
    }
    said
}

/// Generate a unique ID with a customizable prefix.
///
/// Format: `{prefix}-{timestamp_ms}-{uuid_fragment}`
pub fn generate_id(prefix: &str) -> String {
    let ts = chrono::Utc::now().timestamp_millis();
    let r = uuid::Uuid::new_v4().to_string();
    format!("{prefix}-{ts}-{}", &r[..6])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_says_why_once_and_never_repeats_a_web_address() {
        let gone = std::fs::read_to_string("/no/such/file").unwrap_err();
        let e = anyhow::Error::new(gone).context("reading note: a.md");
        let said = error_text(&e);
        assert!(
            said.starts_with("reading note: a.md: No such file"),
            "{said}"
        );
        assert_eq!(error_text(&e.context(said.clone())), said);

        let e = anyhow::anyhow!("error sending request for url (https://example.com/?key=abc)")
            .context("the page did not load");
        assert_eq!(error_text(&e), "the page did not load");
    }

    #[test]
    fn assert_within_vault_rejects_dotdot_traversal_to_a_not_yet_existing_target() {
        // No caller-side `.contains("..")` guard here on purpose: this proves
        // the function's own contract holds standalone, since `Path::starts_with`
        // does not resolve `..` and a naive lexical fallback would wrongly
        // accept this (candidate.canonicalize() fails because the target
        // doesn't exist, but the traversal still resolves outside the vault).
        let dir = tempfile::TempDir::new().unwrap();
        let outside = tempfile::TempDir::new().unwrap();
        let outside_name = outside.path().file_name().unwrap().to_str().unwrap();
        let rel = format!("../{outside_name}/does-not-exist.md");
        assert!(assert_within_vault(dir.path(), &rel).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn assert_within_vault_follows_links_for_a_file_that_is_not_there_yet() {
        use std::os::unix::fs::symlink;
        let outside = tempfile::TempDir::new().unwrap();
        let dir = tempfile::TempDir::new().unwrap();
        let vault = dir.path().join("vault");
        std::fs::create_dir_all(vault.join("Notebooks")).unwrap();
        symlink(outside.path(), vault.join("Notebooks/out")).unwrap();
        symlink(outside.path().join("none.md"), vault.join("Notebooks/a.md")).unwrap();
        for rel in [
            "Notebooks/out/new.md",
            "Notebooks/out/more/new.md",
            "Notebooks/a.md",
        ] {
            assert!(assert_within_vault(&vault, rel).is_err(), "{rel}");
        }
        // A vault that is itself reached through a link is the usual case on a Mac.
        symlink(&vault, dir.path().join("linked")).unwrap();
        assert_within_vault(&dir.path().join("linked"), "Notebooks/sub/new.md").unwrap();
    }

    #[test]
    fn assert_within_vault_accepts_not_yet_existing_path_within_the_vault() {
        let dir = tempfile::TempDir::new().unwrap();
        assert!(assert_within_vault(dir.path(), "Notebooks/new-note.md").is_ok());
    }
}
