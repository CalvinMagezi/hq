use anyhow::{Context, Result};
use hq_core::types::{Note, SystemContext};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::{notes, sections, system};

/// Main entry point for vault filesystem operations.
#[derive(Debug, Clone)]
pub struct VaultClient {
    vault_path: PathBuf,
}

impl VaultClient {
    pub fn new(vault_path: PathBuf) -> Result<Self> {
        if !vault_path.is_dir() {
            std::fs::create_dir_all(&vault_path)
                .with_context(|| format!("cannot use {} as the vault", vault_path.display()))?;
        }
        // Every note writer in this process now locks across processes in this vault too.
        crate::note_lock::bind_vault(&vault_path);
        Ok(Self { vault_path })
    }

    pub fn vault_path(&self) -> &Path {
        &self.vault_path
    }

    // --- Notes ---

    pub fn read_note(&self, rel_path: &str) -> Result<Note> {
        notes::read_note(&self.vault_path, rel_path)
    }

    /// The note and the file's text as read, from one read of the file.
    pub fn read_note_with_raw(&self, rel_path: &str) -> Result<(Note, String)> {
        notes::read_note_with_raw(&self.vault_path, rel_path)
    }

    /// Write a note. The path must end in `.md`; returns an error for any
    /// other extension to enforce the markdown-first vault invariant. A new note in a folder
    /// whose slash was dropped (`Notebooks/ProjectsChamuka`) is refused with the folder it was
    /// meant for; every note writer reaches the vault through here.
    pub fn write_note(&self, rel_path: &str, note: &Note) -> Result<()> {
        let path = std::path::Path::new(rel_path);
        if path.extension().map(|e| e != "md").unwrap_or(true) {
            anyhow::bail!(
                "vault write rejected: '{}' is not a markdown file (.md). \
                 Non-markdown files must be converted before entering the vault.",
                rel_path
            );
        }
        crate::filing::refuse_slipped_new_note(&self.vault_path, rel_path)?;
        notes::write_note(&self.vault_path, rel_path, note)
    }

    pub fn list_notes(&self, dir: &str) -> Result<Vec<String>> {
        notes::list_notes(&self.vault_path, dir)
    }

    pub fn list_notes_recursive(&self, dir: &str) -> Result<Vec<String>> {
        notes::list_notes_recursive(&self.vault_path, dir)
    }

    pub fn note_exists(&self, rel_path: &str) -> bool {
        self.vault_path.join(rel_path).exists()
    }

    // --- Outline & Section Operations ---

    pub fn extract_outline(&self, rel_path: &str) -> Result<Vec<sections::NoteHeading>> {
        let note = self.read_note(rel_path)?;
        Ok(sections::extract_outline(&note.content))
    }

    pub fn read_section(
        &self,
        rel_path: &str,
        heading: &str,
    ) -> Result<Option<sections::NoteSection>> {
        let note = self.read_note(rel_path)?;
        Ok(sections::read_section(&note.content, heading))
    }

    /// Append to a note, under `heading` when one is given. A heading the note does not have is
    /// added at the end with the text under it; returns whether that happened.
    pub fn append_to_note(
        &self,
        rel_path: &str,
        extra: &str,
        heading: Option<&str>,
    ) -> Result<bool> {
        let mut note = self.read_note(rel_path)?;
        let appended = sections::append_to_note(&note.content, extra, heading);
        note.content = appended.content;
        note.modified_at = chrono::Utc::now();
        self.write_note(rel_path, &note)?;
        Ok(appended.heading_added)
    }

    pub fn patch_section(&self, rel_path: &str, heading: &str, new_body: &str) -> Result<()> {
        let mut note = self.read_note(rel_path)?;
        note.content = sections::patch_section(&note.content, heading, new_body)?;
        note.modified_at = chrono::Utc::now();
        self.write_note(rel_path, &note)
    }

    pub fn extract_links(&self, rel_path: &str) -> Result<Vec<String>> {
        let note = self.read_note(rel_path)?;
        Ok(notes::extract_links(&note.content))
    }

    // --- Reorganization ---

    /// Move a note, rewriting inbound wikilinks. See `reorg::move_note`.
    pub fn move_note(
        &self,
        from: &str,
        to: &str,
        dry_run: bool,
    ) -> Result<crate::reorg::MoveReport> {
        self.move_note_using(from, to, dry_run, None)
    }

    /// Move a folder of notes inside `Notebooks/`. See `reorg::move_folder`.
    pub fn move_folder(
        &self,
        from: &str,
        to: &str,
        dry_run: bool,
    ) -> Result<crate::reorg::FolderMoveReport> {
        self.move_folder_using(from, to, dry_run, None)
    }

    /// [`Self::move_note`], reading only the notes the index says it can touch.
    pub fn move_note_using(
        &self,
        from: &str,
        to: &str,
        dry_run: bool,
        index: Option<&dyn crate::known::NoteIndex>,
    ) -> Result<crate::reorg::MoveReport> {
        crate::reorg::move_note(&self.vault_path, from, to, dry_run, index)
    }

    /// [`Self::move_folder`], the same way.
    pub fn move_folder_using(
        &self,
        from: &str,
        to: &str,
        dry_run: bool,
        index: Option<&dyn crate::known::NoteIndex>,
    ) -> Result<crate::reorg::FolderMoveReport> {
        crate::reorg::move_folder(&self.vault_path, from, to, dry_run, index)
    }

    /// Move a note into `_trash/` (never a hard delete). Returns the trash path.
    pub fn trash_note(&self, rel_path: &str, dry_run: bool) -> Result<String> {
        crate::reorg::trash_note(&self.vault_path, rel_path, dry_run)
    }

    /// The notes in the trash, newest first.
    pub fn list_trash(&self) -> Result<Vec<crate::reorg::TrashedNote>> {
        crate::reorg::list_trash(&self.vault_path)
    }

    /// The text of a note in the trash.
    pub fn read_trashed(&self, trash_rel: &str) -> Result<String> {
        crate::reorg::read_trashed(&self.vault_path, trash_rel)
    }

    /// Remove one trashed note for good. Returns the path it had before it was deleted.
    pub fn purge_trashed(&self, trash_rel: &str) -> Result<String> {
        crate::reorg::purge_trashed(&self.vault_path, trash_rel)
    }

    /// Put a trashed note back, never over another note.
    pub fn restore_note(&self, trash_rel: &str) -> Result<crate::reorg::RestoredNote> {
        crate::reorg::restore_note(&self.vault_path, trash_rel)
    }

    /// Set frontmatter keys, add a tag and put `prefix` above the body of `raw`, in one atomic write.
    pub fn prepend_to_note(
        &self,
        rel_path: &str,
        raw: &str,
        set: HashMap<String, serde_yaml::Value>,
        tag: &str,
        prefix: &str,
    ) -> Result<()> {
        crate::reorg::prepend_to_note(&self.vault_path, rel_path, raw, set, tag, prefix)
    }

    /// Set and/or remove frontmatter keys on a note, preserving the body.
    pub fn update_frontmatter(
        &self,
        rel_path: &str,
        set: HashMap<String, serde_yaml::Value>,
        remove: Vec<String>,
    ) -> Result<()> {
        crate::reorg::update_frontmatter(&self.vault_path, rel_path, set, remove)
    }

    // --- System Context ---

    pub fn get_system_context(&self) -> Result<SystemContext> {
        system::get_system_context(&self.vault_path)
    }

    pub fn read_system_file(&self, name: &str) -> Result<String> {
        system::read_system_file(&self.vault_path, name)
    }

    pub fn write_system_file(&self, name: &str, content: &str) -> Result<()> {
        system::write_system_file(&self.vault_path, name, content)
    }

    // --- Stats ---

    /// Returns (note_count, db_size_bytes).
    pub fn get_stats(&self) -> Result<(usize, u64)> {
        let all_notes = notes::list_notes_recursive(&self.vault_path, "")?;
        let db_path = self.vault_path.join("_data").join("vault.db");
        let db_size = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
        Ok((all_notes.len(), db_size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vault_path_that_is_a_file_is_refused_by_name() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let error = VaultClient::new(file.path().to_path_buf()).unwrap_err();
        assert!(error.to_string().contains(file.path().to_str().unwrap()));
    }

    fn note(path: &str) -> Note {
        Note {
            title: "T".into(),
            content: "body".into(),
            path: path.into(),
            frontmatter: HashMap::new(),
            note_type: None,
            tags: vec![],
            pinned: false,
            source: None,
            embedding_status: None,
            created_at: None,
            updated_at: None,
            modified_at: chrono::Utc::now(),
        }
    }

    const HAND_WRITTEN: &str = "---\n# kept by hand\nzeta: last alphabetically\ntitle: Plan\nreview_by: 2027-01-31\ntags:\n- one\n- two\naudience: private # not for drafts\n---\n\n# Plan\n\n## Notes\n\nold\n";

    fn head(raw: &str) -> &str {
        hq_core::frontmatter_utils::split_frontmatter(raw)
            .0
            .unwrap()
    }

    #[test]
    fn read_change_and_write_keeps_the_frontmatter_as_it_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let vault = VaultClient::new(dir.path().to_path_buf()).unwrap();
        let rel = "Notebooks/Plan.md";
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        std::fs::write(dir.path().join(rel), HAND_WRITTEN).unwrap();

        vault.patch_section(rel, "Notes", "patched").unwrap();
        vault.append_to_note(rel, "added line", None).unwrap();
        let mut note = vault.read_note(rel).unwrap();
        note.content.push_str("\nmore\n");
        vault.write_note(rel, &note).unwrap();

        let raw = std::fs::read_to_string(dir.path().join(rel)).unwrap();
        assert_eq!(head(&raw), head(HAND_WRITTEN));
        assert!(raw.contains("patched") && raw.contains("added line") && raw.contains("more"));
    }

    #[test]
    fn a_frontmatter_update_changes_only_the_named_properties() {
        let dir = tempfile::tempdir().unwrap();
        let vault = VaultClient::new(dir.path().to_path_buf()).unwrap();
        let rel = "Notebooks/Plan.md";
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        std::fs::write(dir.path().join(rel), HAND_WRITTEN).unwrap();

        let set = HashMap::from([("status".to_string(), serde_yaml::Value::from("current"))]);
        vault
            .update_frontmatter(rel, set, vec!["review_by".into()])
            .unwrap();

        let raw = std::fs::read_to_string(dir.path().join(rel)).unwrap();
        let want = format!(
            "{}status: current\n",
            head(HAND_WRITTEN).replace("review_by: 2027-01-31\n", "")
        );
        assert_eq!(head(&raw), want);
    }

    #[test]
    fn a_new_note_in_a_slash_dropped_folder_is_refused_and_nothing_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let vault = VaultClient::new(dir.path().to_path_buf()).unwrap();
        vault
            .write_note("Notebooks/Projects/Chamuka/Plan.md", &note("p"))
            .unwrap();

        let rel = "Notebooks/ProjectsFoo/x.md";
        let err = vault.write_note(rel, &note(rel)).unwrap_err().to_string();
        assert!(err.contains("Notebooks/Projects/Foo"), "{err}");
        assert!(!dir.path().join("Notebooks/ProjectsFoo").exists());

        let rel = "NotebooksProjects/x.md";
        assert!(vault.write_note(rel, &note(rel)).is_err());
        assert!(!dir.path().join("NotebooksProjects").exists());
    }
}
