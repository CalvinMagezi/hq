use anyhow::{Context, Result};
use chrono::Utc;
use hq_core::types::Note;
use std::path::{Path, PathBuf};
use tracing::debug;

use crate::frontmatter;

/// Refuses a path that leaves the vault: absolute, with `..`, or resolving through a symlink to
/// somewhere else. Callers such as the context packet pass model-chosen paths here.
fn ensure_inside_vault(vault_path: &Path, rel_path: &str) -> Result<()> {
    use std::path::Component;
    let escapes = Path::new(rel_path).components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    });
    if escapes {
        anyhow::bail!("path escapes the vault: {rel_path}");
    }
    let Ok(real) = vault_path.join(rel_path).canonicalize() else {
        return Ok(());
    };
    let root = vault_path
        .canonicalize()
        .unwrap_or_else(|_| vault_path.to_path_buf());
    if !real.starts_with(&root) {
        anyhow::bail!("path escapes the vault: {rel_path}");
    }
    Ok(())
}

/// Read a note from the vault by relative path.
///
/// If the path has no extension and the exact file doesn't exist, tries
/// appending `.md` automatically (Obsidian-style wikilink tolerance).
pub(crate) fn read_note(vault_path: &Path, rel_path: &str) -> Result<Note> {
    read_note_with_raw(vault_path, rel_path).map(|(note, _)| note)
}

/// Like [`read_note`], also returning the file's text exactly as read, so a caller that needs to
/// hash or measure the file does it on the bytes it already has rather than reading it again
/// (the file can change between two reads, and the second read costs the same as the first).
pub(crate) fn read_note_with_raw(vault_path: &Path, rel_path: &str) -> Result<(Note, String)> {
    ensure_inside_vault(vault_path, rel_path)?;
    let exact = vault_path.join(rel_path);
    let (full_path, effective_rel) = if exact.exists() {
        (exact, rel_path.to_string())
    } else if Path::new(rel_path).extension().is_none() {
        let with_ext = format!("{rel_path}.md");
        let candidate = vault_path.join(&with_ext);
        if candidate.exists() {
            (candidate, with_ext)
        } else {
            (exact, rel_path.to_string())
        }
    } else {
        (exact, rel_path.to_string())
    };
    let rel_path = effective_rel.as_str();
    let raw = std::fs::read_to_string(&full_path)
        .with_context(|| format!("reading note: {}", rel_path))?;

    let (fm, content) = frontmatter::parse(&raw)?;

    let title = fm
        .get("title")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| extract_title_from_content(&content, rel_path));

    let metadata = std::fs::metadata(&full_path)?;
    let modified_at = metadata
        .modified()
        .map(chrono::DateTime::<Utc>::from)
        .unwrap_or_else(|_| Utc::now());

    let tags = frontmatter::yaml_tags(fm.get("tags"));

    let pinned = frontmatter::is_pinned(&fm);

    let note = Note {
        path: rel_path.to_string(),
        title,
        content,
        frontmatter: fm,
        note_type: None,
        tags,
        pinned,
        source: None,
        embedding_status: None,
        created_at: None,
        updated_at: None,
        modified_at,
    };
    Ok((note, raw))
}

/// Replace a file so readers see the old or the new content, never a partial
/// write, and so the write survives a power cut: the temp file and the
/// directory are both flushed to disk (`hq_core::fs_atomic`). An existing
/// note keeps its mode; a new one is created 0600.
pub fn write_atomic(path: &Path, contents: &[u8]) -> Result<()> {
    hq_core::fs_atomic::write_atomic(path, contents)
        .map_err(|e| anyhow::anyhow!("failed to persist vault write to {}: {e}", path.display()))
}

/// Write a note to the vault.
pub(crate) fn write_note(vault_path: &Path, rel_path: &str, note: &Note) -> Result<()> {
    ensure_inside_vault(vault_path, rel_path)?;
    let full_path = vault_path.join(rel_path);

    if let Some(parent) = full_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    // A note that exists keeps its key order, its comments and how its lists were written. One
    // that is there but cannot be read is left alone: it may hold text worth saving.
    let raw = match std::fs::read_to_string(&full_path) {
        Ok(original) => frontmatter::serialize_over(&original, &note.frontmatter, &note.content)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            frontmatter::serialize(&note.frontmatter, &note.content)?
        }
        Err(e) => {
            return Err(e).with_context(|| {
                format!("not written: the note already at {rel_path} cannot be read")
            });
        }
    };
    write_atomic(&full_path, raw.as_bytes())?;
    debug!(path = %rel_path, "wrote note");
    Ok(())
}

/// List all markdown files in a directory (non-recursive).
pub(crate) fn list_notes(vault_path: &Path, dir: &str) -> Result<Vec<String>> {
    let full_path = vault_path.join(dir);
    if !full_path.exists() {
        return Ok(Vec::new());
    }

    let mut paths = Vec::new();
    for entry in std::fs::read_dir(&full_path)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "md")
            && let Ok(rel) = path.strip_prefix(vault_path)
        {
            paths.push(rel.to_string_lossy().to_string());
        }
    }
    paths.sort();
    Ok(paths)
}

/// List all markdown files recursively. Hidden folders, `_data` and the trash below `dir` are
/// left out, and symlinks are not followed, so a link that points back up cannot loop.
pub(crate) fn list_notes_recursive(vault_path: &Path, dir: &str) -> Result<Vec<String>> {
    let mut paths = Vec::new();
    let mut stack = vec![vault_path.join(dir)];
    while let Some(folder) = stack.pop() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            // Not there, or gone since its parent was listed.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(e).with_context(|| format!("listing {}", folder.display()));
            }
        };
        for entry in entries {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !crate::walk::is_excluded_dir(&name) && name != "_data" {
                    stack.push(path);
                }
            } else if kind.is_file()
                && path.extension().is_some_and(|ext| ext == "md")
                && let Ok(rel) = path.strip_prefix(vault_path)
            {
                paths.push(rel.to_string_lossy().to_string());
            }
        }
    }
    paths.sort();
    Ok(paths)
}

/// The first top heading that is really a heading (a `# comment` in a code block is not), or the
/// file name.
fn extract_title_from_content(content: &str, rel_path: &str) -> String {
    if let Some(top) = crate::sections::headings(content).find(|h| h.level == 1) {
        return top.title.to_string();
    }
    PathBuf::from(rel_path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| rel_path.to_string())
}

/// Everything a note links to, by the name the writer used (see [`crate::links::target_names`]).
pub(crate) fn extract_links(content: &str) -> Vec<String> {
    crate::links::target_names(content)
}

#[cfg(test)]
mod atomic_write_tests {
    use super::*;
    use chrono::Utc;
    use std::collections::HashMap;

    #[cfg(unix)]
    #[test]
    fn write_atomic_keeps_an_existing_files_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_atomic(&path, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o644
        );
    }
    use tempfile::TempDir;

    fn test_note(path: &str) -> Note {
        Note {
            title: "Test".to_string(),
            content: "# Test\nHello".to_string(),
            path: path.to_string(),
            frontmatter: HashMap::new(),
            note_type: None,
            tags: Vec::new(),
            pinned: false,
            source: None,
            embedding_status: None,
            created_at: None,
            updated_at: None,
            modified_at: Utc::now(),
        }
    }

    #[test]
    fn write_note_leaves_no_tmp_sidecar_on_success() {
        let dir = TempDir::new().unwrap();
        let vault = dir.path().to_path_buf();

        write_note(&vault, "test.md", &test_note("test.md")).unwrap();

        // the temp file has an opaque name (no .tmp suffix), but verify
        // neither the old-style sidecar nor any stray temp file remains.
        let tmp = vault.join("test.md.tmp");
        assert!(
            !tmp.exists(),
            ".tmp sidecar must not persist after successful write"
        );
        assert!(vault.join("test.md").exists(), "target file must exist");
    }

    #[test]
    fn write_note_cleans_up_tmp_on_failure() {
        let dir = TempDir::new().unwrap();
        let vault = dir.path().to_path_buf();

        // Create the target path as a directory to force persist() to fail
        // (can't atomically replace a directory with a file).
        let target_dir = vault.join("test.md");
        std::fs::create_dir_all(&target_dir).unwrap();

        let result = write_note(&vault, "test.md", &test_note("test.md"));
        assert!(
            result.is_err(),
            "Expected write to fail when target is a directory"
        );

        // No temp files should remain in the vault directory — the temp file
        // cleans up on drop when persist() was not called or failed.
        let leftover: Vec<_> = std::fs::read_dir(&vault)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                // Exclude the directory we created on purpose
                e.path() != target_dir
            })
            .collect();
        assert!(
            leftover.is_empty(),
            "Temp files leaked after failed write: {:?}",
            leftover.iter().map(|e| e.file_name()).collect::<Vec<_>>()
        );
    }
}

#[cfg(test)]
mod section_and_link_tests {
    use super::*;

    #[test]
    fn test_extract_links() {
        let content =
            "Check out [[Project Alpha]] and [[Architecture|Arch Doc]] or [Link](docs/beta.md).";
        let links = extract_links(content);
        assert_eq!(links, vec!["Project Alpha", "Architecture", "docs/beta"]);
    }

    #[test]
    fn read_note_refuses_paths_that_leave_the_vault() {
        let root = tempfile::TempDir::new().unwrap();
        let vault = root.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::write(root.path().join("secret.md"), "outside").unwrap();
        std::fs::write(vault.join("inside.md"), "inside").unwrap();
        let absolute = root.path().join("secret.md");

        assert!(read_note(&vault, "../secret.md").is_err());
        assert!(read_note(&vault, absolute.to_str().unwrap()).is_err());
        assert!(read_note(&vault, "inside.md").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn read_note_refuses_a_symlink_that_points_outside() {
        let root = tempfile::TempDir::new().unwrap();
        let vault = root.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::write(root.path().join("secret.md"), "outside").unwrap();
        std::os::unix::fs::symlink(root.path().join("secret.md"), vault.join("link.md")).unwrap();

        assert!(read_note(&vault, "link.md").is_err());
    }
}
