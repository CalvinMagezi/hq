//! Looks at named files inside an agent's folder: there or not, how big, SHA-256. This is how HQ
//! learns what a helper without HQ tools actually left behind, instead of reading its screen.
//!
//! Only the agent's own folder is looked at. A path that leaves it, by `..`, an absolute path
//! elsewhere or a link, is reported as outside and never opened, so the call cannot be used to
//! probe or hash the rest of the machine.

use crate::error::HostError;
use crate::file_facts::{FileFact, FileState, MAX_HASHED_BYTES, MAX_PATHS};
use crate::proto::ErrorBody;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    name: String,
    paths: Vec<String>,
}

/// The `agent.files` call: whether named files are there in the agent's folder, with size and
/// SHA-256, so HQ can tell what a helper without HQ tools left behind. `folder_of` finds the
/// agent's folder by name. Never leaves that folder.
pub(crate) fn serve(
    params: &Value,
    folder_of: impl FnOnce(&str) -> Result<PathBuf, HostError>,
) -> Result<Value, ErrorBody> {
    let p: Params = serde_json::from_value(params.clone()).map_err(|e| ErrorBody {
        code: "invalid_params".into(),
        message: e.to_string(),
    })?;
    let cwd = folder_of(&p.name).map_err(|e| ErrorBody {
        code: e.code().into(),
        message: e.to_string(),
    })?;
    Ok(json!({ "files": stat(&cwd, &p.paths) }))
}

/// The `agent.head` call: the commit the agent's folder is at, so HQ can tell a reviewer what to
/// check out.
pub(crate) fn serve_head(
    params: &Value,
    folder_of: impl FnOnce(&str) -> Result<PathBuf, HostError>,
) -> Result<Value, ErrorBody> {
    #[derive(serde::Deserialize)]
    struct Named {
        name: String,
    }
    let p: Named = serde_json::from_value(params.clone()).map_err(|e| ErrorBody {
        code: "invalid_params".into(),
        message: e.to_string(),
    })?;
    let cwd = folder_of(&p.name).map_err(|e| ErrorBody {
        code: e.code().into(),
        message: e.to_string(),
    })?;
    Ok(json!({ "head": crate::worktree::head(&cwd) }))
}

/// What the host finds for each of `paths` (at most [`MAX_PATHS`]; the rest are ignored) in `root`.
pub fn stat(root: &Path, paths: &[String]) -> Vec<FileFact> {
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    paths
        .iter()
        .take(MAX_PATHS)
        .map(|p| look(&root, p))
        .collect()
}

fn fact(path: &str, state: FileState) -> FileFact {
    FileFact {
        path: path.to_string(),
        state,
        bytes: None,
        sha256: None,
    }
}

fn look(root: &Path, asked: &str) -> FileFact {
    if asked.is_empty() || asked.chars().any(char::is_control) {
        return fact(asked, FileState::Outside);
    }
    let given = Path::new(asked);
    if given
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return fact(asked, FileState::Outside);
    }
    let full: PathBuf = if given.is_absolute() {
        given.to_path_buf()
    } else {
        root.join(given)
    };
    // The lexical check first, so an absolute path elsewhere is never even resolved.
    if !full.starts_with(root) {
        // The agent's folder may have been given through a link; compare resolved parents.
        let resolved_parent = full
            .parent()
            .and_then(|p| std::fs::canonicalize(p).ok())
            .map(|p| p.join(full.file_name().unwrap_or_default()));
        if !resolved_parent.is_some_and(|p| p.starts_with(root)) {
            return fact(asked, FileState::Outside);
        }
    }
    let resolved = match std::fs::canonicalize(&full) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return fact(asked, FileState::Missing);
        }
        Err(_) => return fact(asked, FileState::Outside),
    };
    if !resolved.starts_with(root) {
        return fact(asked, FileState::Outside);
    }
    let Ok(meta) = std::fs::metadata(&resolved) else {
        return fact(asked, FileState::Missing);
    };
    if !meta.is_file() {
        return fact(asked, FileState::NotAFile);
    }
    let bytes = meta.len();
    FileFact {
        path: asked.to_string(),
        state: FileState::Found,
        bytes: Some(bytes),
        sha256: (bytes <= MAX_HASHED_BYTES)
            .then(|| hash(&resolved))
            .flatten(),
    }
}

fn hash(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(format!("{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_file_in_the_folder_is_found_with_its_size_and_hash() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("docs")).unwrap();
        std::fs::write(dir.path().join("docs/report.md"), "hello").unwrap();
        let facts = stat(dir.path(), &paths(&["docs/report.md", "docs/none.md"]));
        assert_eq!(facts[0].state, FileState::Found);
        assert_eq!(facts[0].bytes, Some(5));
        assert_eq!(
            facts[0].sha256.as_deref(),
            Some("2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824")
        );
        assert_eq!(facts[1].state, FileState::Missing);
        assert!(facts[1].sha256.is_none());
    }

    #[test]
    fn a_path_that_leaves_the_folder_is_never_opened() {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("work");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(outer.path().join("secret.txt"), "x").unwrap();
        let abs = outer
            .path()
            .join("secret.txt")
            .to_string_lossy()
            .to_string();
        let facts = stat(
            &root,
            &[abs, "../secret.txt".into(), "a/../../secret.txt".into()],
        );
        assert!(
            facts.iter().all(|f| f.state == FileState::Outside),
            "{facts:?}"
        );
        assert!(
            facts
                .iter()
                .all(|f| f.sha256.is_none() && f.bytes.is_none())
        );
    }

    #[test]
    fn a_link_out_of_the_folder_is_outside_and_a_folder_is_not_a_file() {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("work");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(root.join("sub")).unwrap();
        std::fs::write(outer.path().join("secret.txt"), "x").unwrap();
        std::os::unix::fs::symlink(outer.path().join("secret.txt"), root.join("link.txt")).unwrap();
        let facts = stat(&root, &paths(&["link.txt", "sub"]));
        assert_eq!(facts[0].state, FileState::Outside);
        assert_eq!(facts[1].state, FileState::NotAFile);
    }

    #[test]
    fn an_absolute_path_inside_the_folder_works_and_the_list_is_capped() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "a").unwrap();
        let abs = dir.path().join("a.txt").to_string_lossy().to_string();
        assert_eq!(stat(dir.path(), &[abs])[0].state, FileState::Found);
        let many: Vec<String> = (0..40).map(|i| format!("f{i}.txt")).collect();
        assert_eq!(stat(dir.path(), &many).len(), MAX_PATHS);
    }
}
