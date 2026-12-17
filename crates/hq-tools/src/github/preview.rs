//! What a native edge session is about to push, as file-level diff stats, read before
//! `github_write` runs. The changed set is the one `github_write` would publish (`changes`); the
//! old text of each file comes from the base commit over the read-only contents API. No model.

use super::changes::{Change, changes};
use super::tarball::{Base, load_base};
use super::{GithubReadTool, clone_root, records_root, scoped};
use crate::harness_session::edge::scope::{self, ChangeKind, DiffStats, FileDiff};
use anyhow::{Context, Result};
use base64::Engine;
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};
use std::collections::HashMap;

/// Base files read over the network per preview; the rest are counted without their old text.
const MAX_BASE_READS: usize = 30;

pub(super) async fn diff_stats(workspace: &str, repo: &str) -> Result<DiffStats> {
    let clones = scoped(&clone_root(), Some(workspace));
    let checkout = clones.join(repo);
    let records = scoped(&records_root(), Some(workspace)).join(repo);
    let base = load_base(&records)
        .filter(|b| b.repo == repo)
        .with_context(|| format!("no github_clone checkout of {repo} to compare"))?;
    let found = {
        let (base, checkout, clones) = (base.clone(), checkout.clone(), clones.clone());
        tokio::task::spawn_blocking(move || changes(&checkout, &clones, &base, &[])).await??
    };
    let mut olds: HashMap<String, Option<String>> = HashMap::new();
    for change in found
        .iter()
        .filter(|c| in_base(&base, &c.path))
        .take(MAX_BASE_READS)
    {
        let old = base_text(repo, &base.commit, &change.path).await;
        olds.insert(change.path.clone(), old);
    }
    Ok(build(&found, &base, &olds))
}

fn in_base(base: &Base, path: &str) -> bool {
    base.files.iter().any(|f| f.path == path)
}

/// The diff of `found` against the base. `olds` holds the base text of each file read; a file
/// in the base with no entry (or `None`) is counted without its old text and marked approximate.
pub(super) fn build(
    found: &[Change],
    base: &Base,
    olds: &HashMap<String, Option<String>>,
) -> DiffStats {
    let mut files: Vec<FileDiff> = found
        .iter()
        .map(|c| {
            let existed = in_base(base, &c.path);
            let old = olds.get(&c.path).and_then(|o| o.as_deref());
            let new = c.content.as_deref().map(std::str::from_utf8);
            let (kind, added, removed, approx) = match (existed, new) {
                (false, Some(Ok(text))) => (ChangeKind::Added, count(text), 0, false),
                (false, Some(Err(_))) => (ChangeKind::Added, 0, 0, true),
                (true, None) => match old {
                    Some(text) => (ChangeKind::Deleted, 0, count(text), false),
                    None => (ChangeKind::Deleted, 0, 0, true),
                },
                (true, Some(Ok(text))) => match old {
                    Some(old) => {
                        let (a, r, approx) = scope::line_delta(old, text);
                        (ChangeKind::Modified, a, r, approx)
                    }
                    None => (ChangeKind::Modified, count(text), 0, true),
                },
                (true, Some(Err(_))) => (ChangeKind::Modified, 0, 0, true),
                // A deletion of a file the base never had: nothing to publish.
                (false, None) => (ChangeKind::Deleted, 0, 0, true),
            };
            FileDiff {
                path: c.path.clone(),
                kind,
                added,
                removed,
                approx,
            }
        })
        .collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    DiffStats { files }
}

fn count(text: &str) -> u32 {
    text.lines().count() as u32
}

/// The text of `path` at `commit`, or `None` when it cannot be read (too large, not text, an
/// error): the caller then counts the file without it.
async fn base_text(repo: &str, commit: &str, path: &str) -> Option<String> {
    let reply = GithubReadTool
        .execute(json!({ "action": "file", "repo": repo, "path": path, "ref": commit }))
        .await
        .ok()?;
    decode(reply["output"].as_str()?)
}

fn decode(output: &str) -> Option<String> {
    let v: Value = serde_json::from_str(output).ok()?;
    if v["encoding"].as_str()? != "base64" {
        return None;
    }
    let packed: String = v["content"]
        .as_str()?
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(packed)
        .ok()?;
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::super::tarball::BaseFile;
    use super::*;

    fn base(paths: &[&str]) -> Base {
        Base {
            repo: "o/r".into(),
            commit: "a".repeat(40),
            git_ref: None,
            files: paths
                .iter()
                .map(|p| BaseFile {
                    path: p.to_string(),
                    mode: "100644".into(),
                    sha256: String::new(),
                    size: 0,
                    known_secrets: vec![],
                })
                .collect(),
        }
    }

    fn change(path: &str, content: Option<&str>) -> Change {
        Change {
            path: path.into(),
            mode: "100644".into(),
            content: content.map(|c| c.as_bytes().to_vec()),
        }
    }

    #[test]
    fn added_modified_and_deleted_files_get_their_line_counts() {
        let found = [
            change("new.rs", Some("a\nb\nc\n")),
            change("lib.rs", Some("x\nY\nz\nw\n")),
            change("gone.rs", None),
            change("big.rs", Some("q\n")),
        ];
        let olds = HashMap::from([
            ("lib.rs".to_string(), Some("x\ny\nz\n".to_string())),
            ("gone.rs".to_string(), Some("1\n2\n".to_string())),
            ("big.rs".to_string(), None),
        ]);
        let stats = build(&found, &base(&["lib.rs", "gone.rs", "big.rs"]), &olds);
        let by: HashMap<_, _> = stats.files.iter().map(|f| (f.path.as_str(), f)).collect();
        assert_eq!(
            (by["new.rs"].kind, by["new.rs"].added, by["new.rs"].removed),
            (ChangeKind::Added, 3, 0)
        );
        assert_eq!(
            (by["lib.rs"].kind, by["lib.rs"].added, by["lib.rs"].removed),
            (ChangeKind::Modified, 2, 1)
        );
        assert_eq!(
            (by["gone.rs"].kind, by["gone.rs"].removed),
            (ChangeKind::Deleted, 2)
        );
        assert!(by["big.rs"].approx, "an unread base text is an estimate");
        assert_eq!(stats.files[0].path, "big.rs", "sorted by path");
    }

    #[test]
    fn the_contents_api_reply_is_decoded() {
        let encoded = base64::engine::general_purpose::STANDARD.encode("a\nb\n");
        let (head, tail) = encoded.split_at(2);
        let reply = json!({ "encoding": "base64", "content": format!("{head}\n{tail}\n") });
        assert_eq!(decode(&reply.to_string()).as_deref(), Some("a\nb\n"));
        assert_eq!(decode(r#"{"encoding":"none","content":""}"#), None);
    }
}
