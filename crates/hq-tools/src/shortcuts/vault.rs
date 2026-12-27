use hq_tool_api::registry::{HqTool, ToolPolicy};
use serde_json::{Value, json};
use std::path::PathBuf;

pub struct VaultNoteShortcut {
    vault_path: PathBuf,
    /// Records who wrote the note, when there is a database to record in.
    recorder: Option<crate::provenance::Recorder>,
}
pub struct VaultLogShortcut {
    vault_path: PathBuf,
    /// Records who wrote the log, when there is a database to record in.
    recorder: Option<crate::provenance::Recorder>,
}

impl VaultNoteShortcut {
    pub fn new(vault_path: PathBuf) -> Self {
        Self {
            vault_path,
            recorder: None,
        }
    }

    /// Record who wrote each note this shortcut makes.
    pub fn with_recorder(mut self, recorder: crate::provenance::Recorder) -> Self {
        self.recorder = Some(recorder);
        self
    }
}
impl VaultLogShortcut {
    pub fn new(vault_path: PathBuf) -> Self {
        Self {
            vault_path,
            recorder: None,
        }
    }

    /// Record who wrote each line this shortcut logs.
    pub fn with_recorder(mut self, recorder: crate::provenance::Recorder) -> Self {
        self.recorder = Some(recorder);
        self
    }
}

/// The folder under `Notebooks/` a `vault_note` goes in. Nested folders keep their separators
/// (`Projects/Chamuka` is two folders, not one named `ProjectsChamuka`), a leading `Notebooks/`
/// is not repeated, and traversal and empty segments are dropped. Nothing left means `Inbox`.
fn notebook_folder(raw: &str) -> String {
    let mut parts: Vec<String> = raw
        .split(['/', '\\'])
        .map(|part| part.replace("..", "").trim().to_string())
        .filter(|part| !part.is_empty() && part != ".")
        .collect();
    if parts
        .first()
        .is_some_and(|first| first.eq_ignore_ascii_case("Notebooks"))
    {
        parts.remove(0);
    }
    if parts.is_empty() {
        "Inbox".to_string()
    } else {
        parts.join("/")
    }
}

/// The folder under `Notebooks/` that a `vault_note` call with these arguments writes into.
fn asked_folder(args: &Value) -> String {
    let folder = args.get("folder").and_then(Value::as_str);
    notebook_folder(folder.unwrap_or("Inbox"))
}

/// The vault folder a `vault_note` call would write into, for a caller that is held out of some.
/// It is read by the same code the write uses, so no spelling is judged as one folder and written
/// to another.
pub fn vault_note_folder(args: &Value) -> String {
    format!("Notebooks/{}", asked_folder(args))
}

/// Longest title, in characters, that becomes a file name.
const MAX_TITLE_CHARS: usize = 120;

/// The same in bytes, which is what a file system counts: 255, with room left for a number and
/// the ending. Letters outside plain English take two bytes or more.
const MAX_TITLE_BYTES: usize = 200;

/// `title`, or `title 2`, `title 3`... when `Notebooks/<folder>/<title>.md` exists. The flag says
/// whether a number was added. Past 99 the last candidate is used with a timestamp.
fn free_title(vault: &std::path::Path, folder: &str, title: String) -> (String, bool) {
    let taken = |t: &str| vault.join(format!("Notebooks/{folder}/{t}.md")).exists();
    if !taken(&title) {
        return (title, false);
    }
    for n in 2..=99 {
        let candidate = format!("{title} {n}");
        if !taken(&candidate) {
            return (candidate, true);
        }
    }
    (
        format!("{title} {}", chrono::Local::now().format("%Y%m%d-%H%M%S")),
        true,
    )
}

#[async_trait::async_trait]
impl HqTool for VaultNoteShortcut {
    fn name(&self) -> &str {
        "vault_note"
    }

    fn description(&self) -> &str {
        "Write a note to the vault. Auto-title and auto-path. Pass content (markdown)."
    }

    fn parameters(&self) -> Value {
        json!({"type":"object","properties":{"content":{"type":"string","description":"Markdown"},"title":{"type":"string","description":"Title (made if omitted)"},"folder":{"type":"string","description":"Under Notebooks/, e.g. Projects/Name (default: Inbox)"},"tags":{"type":"array","items":{"type":"string"}},"reason":{"type":"string"},"answers":{"type":"array","items":{"type":"string"}},"summary":{"type":"string"}},"required":["content"]})
    }

    fn tool_policy(&self) -> ToolPolicy {
        ToolPolicy::Weak
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, args: Value) -> anyhow::Result<Value> {
        let content = args
            .get("content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required parameter: content"))?
            .to_string();
        let folder = asked_folder(&args);

        // Content that arrives with its own frontmatter keeps one block, merged with ours: wrapping
        // it in a second block is what left nested and unreadable properties in notes.
        let given_title = args.get("title").and_then(|v| v.as_str()).unwrap_or("");
        let hq_vault::frontmatter::MergedNote {
            mut frontmatter,
            title,
            content,
            ..
        } = hq_vault::frontmatter::merge_leading_frontmatter(
            given_title.to_string(),
            &content,
            hq_tool_api::util::arg_str_list(&args, "tags"),
        );

        let title = if title.trim().is_empty() {
            let first_line = content.lines().next().unwrap_or("Untitled");
            let stripped = first_line.trim_start_matches('#').trim();
            stripped.chars().take(60).collect::<String>()
        } else {
            title
        };

        // A slash cannot be in a file name. A hyphen in its place keeps the words apart:
        // "Rent/water" is "Rent-water", not "Rentwater".
        let title: String = title.replace("..", "").replace(['/', '\\'], "-");
        let title = title.trim_matches(|c: char| c == '-' || c.is_whitespace());
        let title = if title.is_empty() {
            "Untitled".to_string()
        } else {
            title.to_string()
        };

        // A file name has a limit, and a pasted paragraph is not a name.
        let title = hq_core::text::truncate_chars(title.trim(), MAX_TITLE_CHARS);
        let title = title[..title.floor_char_boundary(MAX_TITLE_BYTES)].to_string();

        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        // An existing note is never overwritten: a second "Untitled" or "Meeting notes" in the
        // same folder is a different note, and silently replacing the first lost it.
        let (title, renamed) = free_title(&self.vault_path, &folder, title);
        let relative_path = format!("Notebooks/{}/{}.md", folder, title);
        let vault_for_hints = self.vault_path.clone();
        let rel_for_hints = relative_path.clone();
        let db = self.recorder.as_ref().map(|r| r.db());
        let filing = tokio::task::spawn_blocking(move || {
            let index = db.as_deref().map(|d| d as &dyn hq_vault::known::NoteIndex);
            hq_vault::filing::hints_for_new_note(&vault_for_hints, &rel_for_hints, index)
        })
        .await
        .unwrap_or_default();

        crate::note_hints::take(&args, &mut frontmatter);
        let tip = crate::note_hints::tip(&relative_path, &frontmatter, &content);
        frontmatter.insert("title".into(), serde_yaml::Value::String(title.clone()));
        frontmatter
            .entry("created".into())
            .or_insert_with(|| serde_yaml::Value::String(date));
        let note = hq_core::types::Note {
            title: title.clone(),
            content,
            path: relative_path.clone(),
            frontmatter,
            note_type: None,
            tags: Vec::new(),
            pinned: false,
            source: None,
            embedding_status: None,
            created_at: None,
            updated_at: None,
            modified_at: chrono::Utc::now(),
        };
        let vault = hq_vault::VaultClient::new(self.vault_path.clone())?;
        let recorder = self.recorder.clone();
        let rel = relative_path.clone();
        // Run keep + write + record inside spawn_blocking so the NoteGuard is never held across .await.
        tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            let _held = hq_vault::note_lock::lock_note(&rel);
            if let Some(ref rec) = recorder {
                rec.before_write(&rel, &args);
            }
            // Through the vault client: it creates the folder, writes the file whole, and refuses
            // a folder whose slash was dropped, as every other note writer does.
            if let Err(e) = vault.write_note(&rel, &note) {
                if let Some(ref rec) = recorder {
                    rec.discard_kept(&rel, &args);
                }
                return Err(e);
            }
            if let Some(ref rec) = recorder {
                rec.after_write(&rel, &args);
            }
            Ok(())
        })
        .await??;

        let mut result = json!({"written": true, "path": relative_path});
        if renamed {
            result["renamed"] = json!(
                "A note with that name was already in the folder, so this one was saved under a \
                 numbered name and the existing note is untouched. To change the existing note, \
                 use vault_append_note or vault_patch_section on it."
            );
        }
        if !filing.is_empty() {
            result["filing"] = serde_json::to_value(&filing)?;
        }
        if let Some(tip) = tip {
            result["tip"] = json!(tip);
        }
        Ok(result)
    }
}

#[async_trait::async_trait]
impl HqTool for VaultLogShortcut {
    fn name(&self) -> &str {
        "vault_log"
    }

    fn description(&self) -> &str {
        "Append a one-line event to today's activity log in the vault."
    }

    fn parameters(&self) -> Value {
        json!({"type":"object","properties":{"event":{"type":"string","description":"What happened — a short sentence"}},"required":["event"]})
    }

    fn tool_policy(&self) -> ToolPolicy {
        ToolPolicy::Weak
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, args: Value) -> anyhow::Result<Value> {
        let event = args
            .get("event")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required parameter: event"))?
            .to_string();

        let now = chrono::Local::now();
        let date_str = now.format("%Y-%m-%d").to_string();
        let time_str = now.format("%H:%M").to_string();

        let rel = format!("Notebooks/Daily/{date_str}.md");
        let line = format!("- {} {}\n", time_str, event);
        let vault_path = self.vault_path.clone();
        let recorder = self.recorder.clone();
        // Under the note's lock, so two writers (or two processes) cannot both see a missing file,
        // and a line can never land above the header another writer is about to put there. The
        // lock is held in a blocking task, never across an `.await`.
        tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            use std::io::Write;
            // This tool never makes a `VaultClient`, so it names the vault itself; the lock then
            // holds against other processes too.
            hq_vault::note_lock::bind_vault(&vault_path);
            let _held = hq_vault::note_lock::lock_note(&rel);
            if let Some(ref rec) = recorder {
                rec.before_write(&rel, &args);
            }
            let log_path = vault_path.join(&rel);
            let written = (|| -> std::io::Result<()> {
                if let Some(parent) = log_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut file = std::fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(&log_path)?;
                // A new log opens with its date; the header and the first line go in one write.
                let text = if file.metadata()?.len() == 0 {
                    format!("# {date_str}\n\n{line}")
                } else {
                    line
                };
                file.write_all(text.as_bytes())?;
                file.flush()
            })();
            match written {
                Ok(()) => {
                    if let Some(ref rec) = recorder {
                        rec.after_write(&rel, &args);
                    }
                    Ok(())
                }
                Err(e) => {
                    if let Some(ref rec) = recorder {
                        rec.discard_kept(&rel, &args);
                    }
                    Err(e.into())
                }
            }
        })
        .await??;

        Ok(json!({"logged": true}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test]
    async fn note_infers_title_from_first_line_and_strips_leading_hash() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultNoteShortcut::new(tmp.path().to_path_buf());
        let result = tool
            .execute(json!({"content": "# My Great Idea\n\nDetails here."}))
            .await
            .unwrap();
        assert_eq!(result["path"], json!("Notebooks/Inbox/My Great Idea.md"));
        let body = tokio::fs::read_to_string(tmp.path().join("Notebooks/Inbox/My Great Idea.md"))
            .await
            .unwrap();
        assert!(body.contains("title: My Great Idea"));
        assert!(body.contains("Details here."));
    }

    /// Mutation: the note waits for the vault watcher. A search in the same reply then says there
    /// is no such note.
    #[tokio::test]
    async fn a_note_just_written_is_found_by_the_next_search() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(hq_db::Database::open_memory().unwrap());
        let tool = VaultNoteShortcut::new(tmp.path().to_path_buf()).with_recorder(
            crate::provenance::Recorder::new(db.clone(), tmp.path().to_path_buf()),
        );
        tool.execute(json!({"content": "# Heron count\n\nEleven at the lake."}))
            .await
            .unwrap();
        let hits = db
            .with_conn(|c| hq_db::search::keyword_search(c, "heron eleven", 5))
            .unwrap();
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].note_path, "Notebooks/Inbox/Heron count.md");
        // The watcher that comes by later has nothing left to do.
        let again = db
            .with_conn(|c| {
                hq_db::search::reconcile_path(c, tmp.path(), "Notebooks/Inbox/Heron count.md")
            })
            .unwrap();
        assert_eq!(again, hq_db::search::PathOutcome::Unchanged);
    }

    #[tokio::test]
    async fn note_uses_explicit_title_over_inferred_one() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultNoteShortcut::new(tmp.path().to_path_buf());
        let result = tool
            .execute(json!({"content": "# Ignored heading", "title": "Chosen Title"}))
            .await
            .unwrap();
        assert_eq!(result["path"], json!("Notebooks/Inbox/Chosen Title.md"));
    }

    #[tokio::test]
    async fn note_falls_back_to_untitled_when_content_has_no_usable_first_line() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultNoteShortcut::new(tmp.path().to_path_buf());
        let result = tool
            .execute(json!({"content": "# \n\nbody"}))
            .await
            .unwrap();
        assert_eq!(result["path"], json!("Notebooks/Inbox/Untitled.md"));
    }

    #[tokio::test]
    async fn a_slash_in_a_title_keeps_the_words_apart() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultNoteShortcut::new(tmp.path().to_path_buf());
        for (title, path) in [
            ("Rent/water bill", "Notebooks/Inbox/Rent-water bill.md"),
            ("2026/27 budget", "Notebooks/Inbox/2026-27 budget.md"),
            ("/", "Notebooks/Inbox/Untitled.md"),
        ] {
            let result = tool
                .execute(json!({"content": "body", "title": title}))
                .await
                .unwrap();
            assert_eq!(result["path"], json!(path));
        }
    }

    #[tokio::test]
    async fn note_strips_path_traversal_from_folder_and_title() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultNoteShortcut::new(tmp.path().to_path_buf());
        let result = tool
            .execute(json!({
                "content": "body",
                "title": "../../etc/passwd",
                "folder": "../../../tmp"
            }))
            .await
            .unwrap();
        // ".." and path separators are stripped, not rejected outright — the
        // write must land inside Notebooks/, never escape it.
        let path = result["path"].as_str().unwrap();
        assert!(path.starts_with("Notebooks/"));
        assert!(!path.contains(".."));
        assert!(!path.contains('/') || path.matches('/').count() == 2);
    }

    #[tokio::test]
    async fn note_falls_back_to_inbox_when_folder_is_only_traversal_sequences() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultNoteShortcut::new(tmp.path().to_path_buf());
        let result = tool
            .execute(json!({"content": "body", "title": "t", "folder": "../.."}))
            .await
            .unwrap();
        assert_eq!(result["path"], json!("Notebooks/Inbox/t.md"));
    }

    #[tokio::test]
    async fn note_keeps_the_separators_of_a_nested_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultNoteShortcut::new(tmp.path().to_path_buf());
        let result = tool
            .execute(json!({"content": "body", "title": "t", "folder": "Projects/Chamuka"}))
            .await
            .unwrap();
        assert_eq!(result["path"], json!("Notebooks/Projects/Chamuka/t.md"));
        assert!(tmp.path().join("Notebooks/Projects/Chamuka/t.md").exists());
        assert!(!tmp.path().join("Notebooks/ProjectsChamuka").exists());
    }

    #[tokio::test]
    async fn note_refuses_a_folder_with_the_slash_dropped_and_names_the_right_one() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultNoteShortcut::new(tmp.path().to_path_buf());
        tool.execute(json!({"content": "body", "title": "t", "folder": "Projects/Chamuka"}))
            .await
            .unwrap();
        let err = tool
            .execute(json!({"content": "body", "title": "u", "folder": "ProjectsAI Uganda"}))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("Notebooks/Projects/AI Uganda"), "{err}");
        assert!(!tmp.path().join("Notebooks/ProjectsAI Uganda").exists());
    }

    #[tokio::test]
    async fn note_does_not_repeat_a_leading_notebooks_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultNoteShortcut::new(tmp.path().to_path_buf());
        let result = tool
            .execute(json!({"content": "body", "title": "t", "folder": "Notebooks/Projects"}))
            .await
            .unwrap();
        assert_eq!(result["path"], json!("Notebooks/Projects/t.md"));
        let lone = tool
            .execute(json!({"content": "body", "title": "u", "folder": "Notebooks"}))
            .await
            .unwrap();
        assert_eq!(lone["path"], json!("Notebooks/Inbox/u.md"));
    }

    #[tokio::test]
    async fn note_with_its_own_frontmatter_ends_up_with_one_block() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultNoteShortcut::new(tmp.path().to_path_buf());
        let content = "---\ntitle: Weekly sync\ntags: [meeting]\n---\n\n# Weekly sync\n\nNotes.";
        let result = tool.execute(json!({"content": content})).await.unwrap();
        // The title comes from the block, not from the `---` that opens the text.
        assert_eq!(result["path"], json!("Notebooks/Inbox/Weekly sync.md"));
        let body = tokio::fs::read_to_string(tmp.path().join("Notebooks/Inbox/Weekly sync.md"))
            .await
            .unwrap();
        let (block, rest) = hq_core::frontmatter_utils::split_frontmatter(&body);
        assert!(block.is_some());
        assert!(
            !hq_vault::remediation::has_nested_frontmatter(rest),
            "{body}"
        );
        assert!(body.contains("meeting"));
        assert!(body.contains("created:"));
        assert!(rest.contains("Notes."));
    }

    #[tokio::test]
    async fn note_title_with_a_colon_still_reads_back_as_yaml() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultNoteShortcut::new(tmp.path().to_path_buf());
        let title = "Sunbird meeting: local deployment";
        tool.execute(json!({"content": "body", "title": title}))
            .await
            .unwrap();
        let body = tokio::fs::read_to_string(
            tmp.path()
                .join("Notebooks/Inbox/Sunbird meeting: local deployment.md"),
        )
        .await
        .unwrap();
        let (block, _) = hq_core::frontmatter_utils::split_frontmatter(&body);
        let parsed: std::collections::HashMap<String, serde_yaml::Value> =
            serde_yaml::from_str(block.expect("a frontmatter block")).expect("valid YAML");
        assert_eq!(parsed["title"].as_str(), Some(title));
    }

    #[tokio::test]
    async fn a_second_note_with_the_same_title_does_not_overwrite_the_first() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultNoteShortcut::new(tmp.path().to_path_buf());
        tool.execute(json!({"content": "first body", "title": "Sync"}))
            .await
            .unwrap();
        let second = tool
            .execute(json!({"content": "second body", "title": "Sync"}))
            .await
            .unwrap();
        assert_eq!(second["path"], json!("Notebooks/Inbox/Sync 2.md"));
        assert!(second["renamed"].is_string());
        let first = std::fs::read_to_string(tmp.path().join("Notebooks/Inbox/Sync.md")).unwrap();
        assert!(first.contains("first body") && !first.contains("second body"));
        let third = tool
            .execute(json!({"content": "third", "title": "Sync"}))
            .await
            .unwrap();
        assert_eq!(third["path"], json!("Notebooks/Inbox/Sync 3.md"));
    }

    #[tokio::test]
    async fn a_pasted_paragraph_as_title_is_cut_to_a_file_name() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultNoteShortcut::new(tmp.path().to_path_buf());
        let long = "word ".repeat(100);
        let result = tool
            .execute(json!({"content": "body", "title": long}))
            .await
            .unwrap();
        let path = result["path"].as_str().unwrap();
        let name = path.rsplit('/').next().unwrap();
        assert!(
            name.chars().count() <= MAX_TITLE_CHARS + ".md".len(),
            "{name}"
        );
        let long = "é🙂".repeat(90);
        tool.execute(json!({"content": "body", "title": long}))
            .await
            .expect("a name in longer letters still fits the file system");
    }

    #[tokio::test]
    async fn a_folder_spelt_like_an_existing_one_comes_back_with_advice() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultNoteShortcut::new(tmp.path().to_path_buf());
        tool.execute(json!({"content": "x body", "title": "Plan", "folder": "Projects/Agent-HQ"}))
            .await
            .unwrap();
        let result = tool
            .execute(
                json!({"content": "y body", "title": "Roadmap", "folder": "Projects/Agent HQ"}),
            )
            .await
            .unwrap();
        let filing = result["filing"].as_array().expect("filing advice");
        assert_eq!(filing[0]["kind"], json!("similar_folder"));
        assert_eq!(filing[0]["suggestion"], json!("Projects/Agent-HQ"));
        // Advice only: the note was still written where it was asked.
        assert!(
            tmp.path()
                .join("Notebooks/Projects/Agent HQ/Roadmap.md")
                .exists()
        );
    }

    #[tokio::test]
    async fn log_creates_file_with_header_on_first_write() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultLogShortcut::new(tmp.path().to_path_buf());
        tool.execute(json!({"event": "started working"}))
            .await
            .unwrap();

        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let log_path = tmp
            .path()
            .join("Notebooks/Daily")
            .join(format!("{today}.md"));
        let body = tokio::fs::read_to_string(&log_path).await.unwrap();
        assert!(body.starts_with(&format!("# {today}\n\n")));
        assert!(body.contains("started working"));
    }

    #[tokio::test]
    async fn log_appends_without_repeating_the_header_on_subsequent_events() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = VaultLogShortcut::new(tmp.path().to_path_buf());
        tool.execute(json!({"event": "first event"})).await.unwrap();
        tool.execute(json!({"event": "second event"}))
            .await
            .unwrap();

        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let log_path = tmp
            .path()
            .join("Notebooks/Daily")
            .join(format!("{today}.md"));
        let body = tokio::fs::read_to_string(&log_path).await.unwrap();
        assert_eq!(body.matches(&format!("# {today}")).count(), 1);
        assert!(body.contains("first event"));
        assert!(body.contains("second event"));
    }

    #[tokio::test]
    async fn log_lines_from_many_writers_all_land_under_one_header() {
        let tmp = tempfile::tempdir().unwrap();
        let mut writers = Vec::new();
        for i in 0..40 {
            let path = tmp.path().to_path_buf();
            writers.push(tokio::spawn(async move {
                VaultLogShortcut::new(path)
                    .execute(json!({"event": format!("event {i}")}))
                    .await
                    .unwrap();
            }));
        }
        for w in writers {
            w.await.unwrap();
        }
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let body = std::fs::read_to_string(
            tmp.path()
                .join("Notebooks/Daily")
                .join(format!("{today}.md")),
        )
        .unwrap();
        assert!(body.starts_with(&format!("# {today}\n\n- ")), "{body}");
        assert_eq!(body.matches("# ").count(), 1, "one header: {body}");
        for i in 0..40 {
            assert!(body.contains(&format!("event {i}\n")), "event {i} missing");
        }
    }

    #[tokio::test]
    async fn a_logged_line_is_recorded_against_who_wrote_it() {
        let tmp = tempfile::tempdir().unwrap();
        let db = std::sync::Arc::new(hq_db::Database::open_memory().unwrap());
        let tool = VaultLogShortcut::new(tmp.path().to_path_buf()).with_recorder(
            crate::provenance::Recorder::new(db.clone(), tmp.path().to_path_buf()),
        );
        tool.execute(json!({"event": "did a thing"})).await.unwrap();
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let rel = format!("Notebooks/Daily/{today}.md");
        let history = db
            .with_conn(|c| hq_db::provenance::history(c, &rel, 5))
            .unwrap();
        assert_eq!(history.len(), 1, "the log write has a provenance row");
    }
}
