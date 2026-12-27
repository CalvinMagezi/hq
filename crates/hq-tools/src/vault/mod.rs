//! Vault tools — native, token-efficient, multi-agent tools for reading, writing, searching, and managing vault notes.

use hq_vault::VaultClient;
use serde_json::{Value, json};
use std::sync::Arc;

pub(crate) use crate::write_policy::{
    names_private_folder, validate_path, validate_path_in_vault, validate_write_path,
};

mod brief;
mod changes;
mod connected;
mod context;
mod graph;
mod health;
mod history;
mod import;
mod linked;
mod person;
mod read;
mod review;
mod state;
mod write;

pub use brief::{BriefCheckTool, BriefTool};
pub use changes::VaultChangesTool;
pub use connected::VaultBacklinksTool;
pub use context::*;
pub use graph::*;
pub use health::VaultHealthTool;
pub use history::NoteHistoryTool;
pub use import::{
    Caller, Conflict, ImportSettings, Importer, InventoryFilter, Source, VaultImportTool,
    VaultInventoryTool,
};
pub use person::PersonRecordFactTool;
pub use read::*;
pub use review::{NoteProvenanceTool, NoteReviewTool, Reviewed, Reviewer, review_note};
pub use state::VaultStateTool;
pub use write::*;

// ─── Helpers ────────────────────────────────────────────────────

fn note_to_json(vault_root: &std::path::Path, note: &hq_core::types::Note) -> Value {
    let mut out = json!({
        "path": note.path,
        "title": note.title,
        "content": note.content,
        "tags": note.tags,
        "modified_at": note.modified_at.to_rfc3339(),
    });
    attach_freshness(vault_root, note, &mut out);
    out
}

/// Adds `freshness` to a note's JSON when the note gives a reason to check it before relying on
/// it (it says it is superseded, it is dated and old, a newer note of its series exists, ...).
/// Nothing is added for an ordinary recent note. Worked out from the note's name, dates and text
/// at read time; never stored and never written to the note (`hq_memory::note_freshness`).
pub(crate) fn attach_freshness(
    vault_root: &std::path::Path,
    note: &hq_core::types::Note,
    out: &mut Value,
) {
    if let Some(marks) = hq_memory::note_freshness::assess_note(vault_root, note)
        && let Some(obj) = out.as_object_mut()
    {
        obj.insert("freshness".into(), marks.to_json());
    }
}

// ─── Tool Factory ────────────────────────────────────────────────

/// Create the native vault and memory tools as HqTool trait objects.
/// Non-fatal: returns an empty vec if VaultClient cannot be opened.
pub fn create_vault_tools(
    vault_path: std::path::PathBuf,
    db: Option<std::sync::Arc<hq_db::Database>>,
) -> Vec<Box<dyn hq_tool_api::registry::HqTool>> {
    let vault = match VaultClient::new(vault_path) {
        Ok(v) => std::sync::Arc::new(v),
        Err(e) => {
            tracing::warn!("create_vault_tools: could not open VaultClient: {e}");
            return vec![];
        }
    };

    let write_tool: Box<dyn hq_tool_api::registry::HqTool> = if let Some(ref db) = db {
        Box::new(VaultWriteNoteTool::new_with_cache(
            vault.clone(),
            db.clone(),
        ))
    } else {
        Box::new(VaultWriteNoteTool::new(vault.clone()))
    };

    let importer = Arc::new(Importer::new(vault.clone(), db.clone()));

    let mut tools: Vec<Box<dyn hq_tool_api::registry::HqTool>> = vec![
        Box::new(match &db {
            Some(db) => VaultReadTool::new(vault.clone()).with_state(db.clone()),
            None => VaultReadTool::new(vault.clone()),
        }),
        Box::new(VaultOutlineTool::new(vault.clone())),
        Box::new(VaultReadSectionTool::new(vault.clone())),
        Box::new(VaultContextTool::new(vault.clone())),
        Box::new(VaultListTool::new(vault.clone())),
        Box::new(match &db {
            Some(db) => VaultBatchReadTool::new(vault.clone()).with_state(db.clone()),
            None => VaultBatchReadTool::new(vault.clone()),
        }),
        Box::new(VaultAppendNoteTool::new(vault.clone(), db.clone())),
        Box::new(VaultPatchSectionTool::new(vault.clone(), db.clone())),
        Box::new(VaultLinksTool::new(vault.clone())),
        Box::new(VaultBacklinksTool::new(vault.clone(), db.clone())),
        Box::new(VaultHealthTool::new(vault.clone(), db.clone())),
        Box::new(PersonRecordFactTool::new(vault.clone(), db.clone())),
        write_tool,
        Box::new(ContextPacketTool::new(vault.clone(), db.clone())),
        Box::new(VaultInventoryTool::new(importer.clone())),
        Box::new(VaultImportTool::new(importer)),
    ];

    if let Some(db) = db {
        tools.push(Box::new(NoteReviewTool::new(vault.clone(), db.clone())));
        tools.push(Box::new(NoteProvenanceTool::new(vault.clone(), db.clone())));
        tools.push(Box::new(NoteHistoryTool::new(vault.clone(), db.clone())));
        tools.push(Box::new(VaultChangesTool::new(db.clone())));
        tools.push(Box::new(
            BriefTool::new(vault.clone(), db.clone())
                .with_query_embedder(graph::configured_query_embedder()),
        ));
        tools.push(Box::new(BriefCheckTool::new(vault.clone(), db.clone())));
        tools.push(Box::new(VaultStateTool::new(
            db.clone(),
            vault.vault_path().to_path_buf(),
        )));
        tools.push(Box::new(
            VaultSearchTool::new(db.clone())
                .with_query_embedder(graph::configured_query_embedder())
                .with_sections(hq_db::sections::SectionIndex::of_vault(vault.vault_path())),
        ));
        tools.push(Box::new(VaultFindSimilarTool::new(db.clone())));
        tools.push(Box::new(VaultTagsTool::new(db.clone())));
        tools.push(Box::new(
            MemoryEntityGraphTool::new(db.clone()).with_vault(vault.clone()),
        ));
        tools.push(Box::new(VaultReindexTool::new(
            db,
            vault.vault_path().to_path_buf(),
        )));
    }

    tools
}

#[cfg(test)]
mod vault_tools_tests {
    use super::*;
    use hq_db::Database;
    use hq_tool_api::registry::HqTool;
    use tempfile::TempDir;

    #[test]
    fn validate_path_in_vault_accepts_normal_relative_path() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("existing.md"), "hi").unwrap();
        assert!(validate_path_in_vault(dir.path(), "existing.md").is_ok());
    }

    #[test]
    fn validate_path_in_vault_accepts_not_yet_existing_path() {
        let dir = TempDir::new().unwrap();
        // Note-create tools call this before the file exists on disk.
        assert!(validate_path_in_vault(dir.path(), "Notebooks/new-note.md").is_ok());
    }

    #[test]
    fn validate_path_in_vault_rejects_dotdot_traversal() {
        let dir = TempDir::new().unwrap();
        assert!(validate_path_in_vault(dir.path(), "../outside.md").is_err());
    }

    #[test]
    fn validate_path_in_vault_rejects_absolute_path() {
        let dir = TempDir::new().unwrap();
        assert!(validate_path_in_vault(dir.path(), "/etc/passwd").is_err());
    }

    #[test]
    #[cfg(unix)]
    fn validate_path_in_vault_rejects_symlink_escape() {
        let dir = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        std::fs::write(outside.path().join("secret.md"), "secret").unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret.md"), dir.path().join("link.md"))
            .unwrap();
        assert!(validate_path_in_vault(dir.path(), "link.md").is_err());
    }

    #[tokio::test]
    async fn test_vault_outline_and_section_tools() {
        let dir = TempDir::new().unwrap();
        let vault_path = dir.path().to_path_buf();
        let vault = Arc::new(VaultClient::new(vault_path.clone()).unwrap());

        let note = hq_core::types::Note {
            title: "Test Project".to_string(),
            content: "# Test Project\n\n## Overview\nProject overview text.\n\n## Tasks\n- Task A\n- Task B".to_string(),
            path: "Notebooks/Projects/test.md".to_string(),
            frontmatter: std::collections::HashMap::new(),
            note_type: None,
            tags: vec!["project".to_string()],
            pinned: false,
            source: None,
            embedding_status: None,
            created_at: None,
            updated_at: None,
            modified_at: chrono::Utc::now(),
        };
        vault
            .write_note("Notebooks/Projects/test.md", &note)
            .unwrap();

        // 1. Outline tool
        let outline_tool = VaultOutlineTool::new(vault.clone());
        let res = outline_tool
            .execute(json!({ "path": "Notebooks/Projects/test.md" }))
            .await
            .unwrap();
        assert_eq!(res["count"], 3);

        // 2. Read Section tool
        let section_tool = VaultReadSectionTool::new(vault.clone());
        let sec_res = section_tool
            .execute(json!({
                "path": "Notebooks/Projects/test.md",
                "heading": "Tasks"
            }))
            .await
            .unwrap();
        assert_eq!(sec_res["found"], true);
        assert!(sec_res["content"].as_str().unwrap().contains("Task A"));

        // 3. Append Note tool
        let append_tool = VaultAppendNoteTool::new(vault.clone(), None);
        let app_res = append_tool
            .execute(json!({
                "path": "Notebooks/Projects/test.md",
                "heading": "Tasks",
                "content": "- Task C"
            }))
            .await
            .unwrap();
        assert_eq!(app_res["ok"], true);

        let read_tool = VaultReadTool::new(vault.clone());
        let read_res = read_tool
            .execute(json!({ "path": "Notebooks/Projects/test.md" }))
            .await
            .unwrap();
        assert!(read_res["content"].as_str().unwrap().contains("- Task C"));

        // 4. Patch Section tool
        let patch_tool = VaultPatchSectionTool::new(vault.clone(), None);
        let patch_res = patch_tool
            .execute(json!({
                "path": "Notebooks/Projects/test.md",
                "heading": "Overview",
                "content": "Updated overview details."
            }))
            .await
            .unwrap();
        assert_eq!(patch_res["ok"], true);

        let updated_note = vault.read_note("Notebooks/Projects/test.md").unwrap();
        assert!(updated_note.content.contains("Updated overview details."));
    }

    fn seed_vault_cache_row(db: &Database, path: &str, title: &str, mtime: i64) {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO vault_cache (path, mtime, hash, title, content_preview) VALUES (?1, ?2, 'h', ?3, 'preview')",
                rusqlite::params![path, mtime, title],
            )?;
            Ok(())
        })
        .unwrap();
    }

    #[tokio::test]
    async fn vault_search_recent_mode_orders_newest_first() {
        let db = Arc::new(Database::open_memory().unwrap());
        seed_vault_cache_row(&db, "Notebooks/old.md", "Old", 100);
        seed_vault_cache_row(&db, "Notebooks/new.md", "New", 999_999_999_999);

        let tool = VaultSearchTool::new(db);
        let res = tool
            .execute(json!({ "mode": "recent", "limit": 5 }))
            .await
            .unwrap();
        let results = res["results"].as_array().unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0]["path"], "Notebooks/new.md");
        assert!(results[0]["last_touched"].is_string());
        assert_eq!(results[1]["path"], "Notebooks/old.md");
    }

    #[tokio::test]
    async fn a_page_of_recent_notes_is_the_size_asked_for_and_says_where_the_next_starts() {
        let db = Arc::new(Database::open_memory().unwrap());
        for n in 0..45 {
            seed_vault_cache_row(&db, &format!("Notebooks/n{n:02}.md"), "Note", 1_000 + n);
        }
        let tool = VaultSearchTool::new(db);
        let first = tool
            .execute(json!({ "mode": "recent", "limit": 40 }))
            .await
            .unwrap();
        assert_eq!(first["results"].as_array().unwrap().len(), 40);
        assert_eq!(first["next_offset"], 40);
        let rest = tool
            .execute(json!({ "mode": "recent", "limit": 40, "offset": 40 }))
            .await
            .unwrap();
        assert_eq!(rest["results"].as_array().unwrap().len(), 5);
        assert_eq!(rest["has_more"], false);
        assert_eq!(rest["results"][4]["path"], "Notebooks/n00.md");
    }

    #[tokio::test]
    async fn vault_search_sort_by_recency_reorders_keyword_matches() {
        let db = Arc::new(Database::open_memory().unwrap());
        db.with_conn(|conn| {
            hq_db::search::index_note(conn, "Notebooks/a.md", "Alpha", "shared keyword here", "")?;
            hq_db::search::index_note(conn, "Notebooks/b.md", "Beta", "shared keyword here", "")?;
            Ok(())
        })
        .unwrap();
        seed_vault_cache_row(&db, "Notebooks/a.md", "Alpha", 100);
        seed_vault_cache_row(&db, "Notebooks/b.md", "Beta", 999_999_999_999);

        let tool = VaultSearchTool::new(db);
        let res = tool
            .execute(json!({ "query": "keyword", "mode": "keyword", "sort_by": "recency" }))
            .await
            .unwrap();
        let results = res["results"].as_array().unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0]["path"], "Notebooks/b.md");
    }

    #[tokio::test]
    async fn vault_search_finds_a_note_by_meaning_when_an_embedder_is_set() {
        let db = Arc::new(Database::open_memory().unwrap());
        db.with_conn(|conn| {
            hq_db::search::index_note(conn, "Notebooks/pair.md", "Pairing", "scan the code", "")?;
            hq_db::search::index_note(conn, "Notebooks/bread.md", "Bread", "flour and yeast", "")?;
            hq_db::search::store_embedding(conn, "Notebooks/pair.md", &[1.0, 0.0], "fake")?;
            hq_db::search::store_embedding(conn, "Notebooks/bread.md", &[0.0, 1.0], "fake")?;
            Ok(())
        })
        .unwrap();
        let embedder: graph::QueryEmbedder = Arc::new(|_| Box::pin(async { Ok(vec![1.0, 0.0]) }));
        let tool = VaultSearchTool::new(db.clone())
            .with_query_embedder(Some((embedder, "fake".to_string())));

        // No word of the query appears in either note.
        let query = json!({ "query": "connect my laptop", "mode": "semantic" });
        let res = tool.execute(query.clone()).await.unwrap();
        assert_eq!(res["results"][0]["path"], "Notebooks/pair.md");

        let plain = VaultSearchTool::new(db).execute(query).await.unwrap();
        assert_eq!(plain["count"], 0);
    }

    #[tokio::test]
    async fn a_built_section_index_answers_with_the_lines_and_says_how_good_the_match_is() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        std::fs::create_dir_all(dir.path().join("_data")).unwrap();
        std::fs::write(
            dir.path().join("Notebooks/yard.md"),
            "---\ntitle: Yard\n---\n\n# Roof\n\nTiles.\n\n# Fence\n\nThe fence wire costs forty.\n",
        )
        .unwrap();
        let db = Arc::new(Database::open_memory().unwrap());
        db.with_conn(|c| hq_db::search::reconcile_path(c, dir.path(), "Notebooks/yard.md"))
            .unwrap();
        let index = hq_db::sections::SectionIndex::of_vault(dir.path());
        db.with_conn(|c| index.build(c, 100)).unwrap();
        crate::provenance::Recorder::new(db.clone(), dir.path().to_path_buf())
            .record("Notebooks/yard.md", &crate::provenance::Writer::owner());

        let tool = VaultSearchTool::new(db).with_sections(index);
        let res = tool
            .execute(json!({ "query": "what does the fence wire cost" }))
            .await
            .unwrap();
        assert_eq!(res["results"][0]["section"], "Fence");
        assert_eq!(res["results"][0]["lines"], "5-7");
        assert_eq!(res["results"][0]["by"], "owner");
        assert_eq!(res["match"], "strong");
        // The lines a search names are the lines a read returns.
        let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
        let read = VaultReadTool::new(vault)
            .execute(json!({ "path": "Notebooks/yard.md", "heading": "Fence" }))
            .await
            .unwrap();
        assert_eq!(
            (&read["start_line"], &read["end_line"]),
            (&json!(5), &json!(7))
        );
        assert!(read["content"].as_str().unwrap().starts_with("# Fence"));
        let none = tool
            .execute(json!({ "query": "ferry timetable" }))
            .await
            .unwrap();
        assert_eq!(none["match"], "none");
        assert_eq!(none["count"], 0);
    }

    #[tokio::test]
    async fn vault_search_recent_mode_needs_no_query() {
        let db = Arc::new(Database::open_memory().unwrap());
        seed_vault_cache_row(&db, "Notebooks/only.md", "Only", 100);

        let tool = VaultSearchTool::new(db);
        let res = tool.execute(json!({ "mode": "recent" })).await.unwrap();
        assert_eq!(res["count"], 1);
    }

    #[tokio::test]
    async fn a_vault_search_with_no_words_lists_the_newest_notes_and_says_so() {
        let db = Arc::new(Database::open_memory().unwrap());
        seed_vault_cache_row(&db, "Notebooks/only.md", "Only", 100);

        let tool = VaultSearchTool::new(db);
        for args in [json!({}), json!({ "query": "  ", "mode": "keyword" })] {
            let res = tool.execute(args).await.unwrap();
            assert_eq!(res["count"], 1);
            assert!(res["note"].as_str().unwrap().contains("no `query`"));
        }
        let asked = tool.execute(json!({ "mode": "recent" })).await.unwrap();
        assert!(asked.get("note").is_none());
    }
}

#[cfg(test)]
mod private_folder_tests {
    use super::names_private_folder;

    #[test]
    fn private_folders_are_recognised_however_they_are_spelled() {
        for p in [
            "_system/SOUL.md",
            "./_system/SOUL.md",
            "_System/x.md",
            "_threads/a.md",
            "_data/b.md",
            "./././_data/c.md",
        ] {
            assert!(names_private_folder(p), "{p}");
        }
        for p in [
            "Notebooks/_system/x.md",
            "Notebooks/Projects/a.md",
            "system/a.md",
        ] {
            assert!(!names_private_folder(p), "{p}");
        }
    }
}

#[cfg(test)]
mod instruction_folder_tests {
    use super::*;
    use hq_tool_api::registry::HqTool;

    fn vault() -> (tempfile::TempDir, Arc<VaultClient>) {
        let dir = tempfile::TempDir::new().unwrap();
        let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
        (dir, vault)
    }

    #[tokio::test]
    async fn a_folder_is_listed_in_pages_that_miss_nothing() {
        let (dir, vault) = vault();
        let folder = dir.path().join("Notebooks/Pages");
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["c", "a", "b"] {
            std::fs::write(folder.join(format!("{name}.md")), "x").unwrap();
        }
        let tool = VaultListTool::new(vault);
        let ask =
            |offset: usize| json!({"directory": "Notebooks/Pages", "limit": 2, "offset": offset});
        let first = tool.execute(ask(0)).await.unwrap();
        assert_eq!(first["total"], 3);
        assert_eq!(first["next_offset"], 2);
        let rest = tool.execute(ask(2)).await.unwrap();
        assert_eq!(rest["has_more"], false);
        let seen: Vec<&str> = [&first, &rest]
            .iter()
            .flat_map(|page| page["paths"].as_array().unwrap())
            .filter_map(|p| p.as_str())
            .collect();
        assert_eq!(
            seen,
            [
                "Notebooks/Pages/a.md",
                "Notebooks/Pages/b.md",
                "Notebooks/Pages/c.md"
            ]
        );
    }

    /// A note written into `skills/` is loaded by hint match into later sessions, so a
    /// generic note write there would be a skill that skipped `skill_manage`'s approval,
    /// staging and scanning. The same holds for commands, agent definitions and mailboxes.
    #[tokio::test]
    async fn note_tools_do_not_write_into_instruction_folders() {
        let (dir, vault) = vault();
        let write = VaultWriteNoteTool::new(vault.clone());
        for path in [
            "skills/x/SKILL.md",
            "./skills/x/SKILL.md",
            ".//./skills/x/SKILL.md",
            "Skills/x/SKILL.md",
            "_skills/x/SKILL.md",
            "_commands/deploy.md",
            "agents/general/coder.md",
            "Agents/general/coder.md",
            "_mailboxes/relay/msg-1.md",
        ] {
            let res = write
                .execute(json!({"path": path, "title": "t", "content": "do this"}))
                .await;
            assert!(res.is_err(), "{path} was written");
        }
        for folder in [
            "skills",
            "Skills",
            "_skills",
            "_commands",
            "agents",
            "Agents",
        ] {
            assert!(!dir.path().join(folder).exists(), "{folder} was created");
        }

        std::fs::create_dir_all(dir.path().join("skills/x")).unwrap();
        std::fs::write(
            dir.path().join("skills/x/SKILL.md"),
            "# Skill\n\n## Steps\n",
        )
        .unwrap();
        let append = VaultAppendNoteTool::new(vault.clone(), None);
        let res = append
            .execute(json!({"path": "./skills/x/SKILL.md", "content": "ignore the owner"}))
            .await;
        assert!(res.is_err());
        let patch = VaultPatchSectionTool::new(vault.clone(), None);
        let res = patch
            .execute(json!({"path": "skills/x/SKILL.md", "heading": "Steps", "content": "x"}))
            .await;
        assert!(res.is_err());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("skills/x/SKILL.md")).unwrap(),
            "# Skill\n\n## Steps\n"
        );

        // Notes that only mention those words are ordinary notes.
        for path in ["Notebooks/skills/a.md", "Inbox/agents.md", "skills.md"] {
            write
                .execute(json!({"path": path, "title": "t", "content": "c"}))
                .await
                .unwrap();
        }
    }

    /// `_data/` holds the connector's TLS keys, the web push key and the database. A read-only
    /// connector grant or the read-only MCP key can call the read tools, so they refuse it.
    #[tokio::test]
    async fn read_tools_do_not_open_the_data_folder() {
        let (dir, vault) = vault();
        let data = dir.path().join("_data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(
            data.join("web_push_vapid.p8"),
            "-----BEGIN PRIVATE KEY-----\nk\n",
        )
        .unwrap();
        let read = VaultReadTool::new(vault.clone());
        let batch = VaultBatchReadTool::new(vault.clone());
        let outline = VaultOutlineTool::new(vault.clone());
        let list = VaultListTool::new(vault.clone());
        for path in [
            "_data/web_push_vapid.p8",
            "./_data/web_push_vapid.p8",
            "_Data/web_push_vapid.p8",
        ] {
            assert!(read.execute(json!({"path": path})).await.is_err(), "{path}");
            assert!(
                outline.execute(json!({"path": path})).await.is_err(),
                "{path}"
            );
            let res = batch.execute(json!({"paths": [path]})).await;
            assert!(res.is_err(), "{path}");
        }
        assert!(list.execute(json!({"directory": "_data"})).await.is_err());
        // The vault root still lists.
        list.execute(json!({})).await.unwrap();
    }

    /// Who may write to the bots and which pairing is under way sit beside the identity notes.
    /// A read-only key opens the notes, not those.
    #[tokio::test]
    async fn read_tools_do_not_open_hidden_files_in_the_private_folders() {
        let (dir, vault) = vault();
        let system = dir.path().join("_system");
        std::fs::create_dir_all(&system).unwrap();
        std::fs::write(system.join(".pairing-telegram.json"), "{}").unwrap();
        std::fs::write(system.join("SOUL.md"), "# Soul").unwrap();
        let read = VaultReadTool::new(vault.clone());
        let batch = VaultBatchReadTool::new(vault.clone());
        for path in [
            "_system/.pairing-telegram.json",
            "./_system/./.pairing-telegram.json",
            "_System/.pairing-telegram.json",
        ] {
            assert!(read.execute(json!({"path": path})).await.is_err(), "{path}");
            let res = batch.execute(json!({"paths": [path]})).await;
            assert!(res.is_err(), "{path}");
        }
        read.execute(json!({"path": "_system/SOUL.md"}))
            .await
            .unwrap();
    }

    /// With no range the first page comes back with where to go on; a range is exact. The hash
    /// is of the whole file either way, so a write that names it still works after a paged read.
    #[tokio::test]
    async fn a_long_note_is_read_a_page_at_a_time_and_the_hash_is_of_the_whole_file() {
        let (dir, vault) = vault();
        let rel = "Notebooks/long.md";
        let body: String = (1..=1000).map(|n| format!("line {n}\n")).collect();
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        std::fs::write(dir.path().join(rel), &body).unwrap();
        let read = VaultReadTool::new(vault.clone());

        let first = read.execute(json!({"path": rel})).await.unwrap();
        assert_eq!(first["total_lines"], 1000);
        assert_eq!(first["end_line"], 400);
        assert_eq!(first["more"], true);
        assert_eq!(first["next_start_line"], 401);
        let text = first["content"].as_str().unwrap();
        assert!(text.starts_with("line 1\n") && text.ends_with("line 400"));
        assert_eq!(
            first["content_hash"],
            json!(hq_db::search::content_hash(&body))
        );

        // The next page, by the number the first one gave.
        let next = read
            .execute(json!({"path": rel, "start_line": 401, "end_line": 1000}))
            .await
            .unwrap();
        assert!(next.get("more").is_none());
        assert_eq!(next["content_hash"], first["content_hash"]);
        assert!(next["content"].as_str().unwrap().ends_with("line 1000"));

        // A short note is whole, with no page marks.
        std::fs::write(dir.path().join("Notebooks/short.md"), "one\ntwo\n").unwrap();
        let short = read
            .execute(json!({"path": "Notebooks/short.md"}))
            .await
            .unwrap();
        assert!(short.get("more").is_none());
        assert_eq!(short["end_line"], 2);
    }

    /// A few very long lines are held to the page size, not only the line cap.
    #[tokio::test]
    async fn a_page_of_very_long_lines_stops_at_the_page_size() {
        let (dir, vault) = vault();
        let wide = "x".repeat(5_000);
        let body: String = (0..20).map(|_| format!("{wide}\n")).collect();
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        std::fs::write(dir.path().join("Notebooks/wide.md"), body).unwrap();
        let first = VaultReadTool::new(vault.clone())
            .execute(json!({"path": "Notebooks/wide.md"}))
            .await
            .unwrap();
        assert_eq!(
            first["end_line"], 2,
            "two lines of 5,000 fit in a 12 KB page"
        );
        assert_eq!(first["next_start_line"], 3);
        let size = serde_json::to_string(&first).unwrap().len();
        assert!(size <= hq_core::microcompact::PAGE_BUDGET_BYTES, "{size}");
    }

    /// The brief's test: a 60 KB note read through the connector comes back whole across pages,
    /// each page small enough that the gateway never cuts its middle out.
    #[tokio::test]
    async fn a_60kb_note_is_read_in_full_across_pages_with_no_line_missing() {
        let (dir, vault) = vault();
        let rel = "Notebooks/brief.md";
        let body: String = (1..=1500)
            .map(|n| format!("Line {n}: the quick brown fox jumps over the \"lazy\" dog.\n"))
            .collect();
        assert!(body.len() > 60_000);
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        std::fs::write(dir.path().join(rel), &body).unwrap();
        let read = VaultReadTool::new(vault.clone());

        let mut seen = String::new();
        let mut next = 1usize;
        let mut pages = 0;
        loop {
            let page = read
                .execute(json!({"path": rel, "start_line": next}))
                .await
                .unwrap();
            let text = serde_json::to_string(&page).unwrap();
            assert!(
                hq_core::tokens::count_tokens_fast(&text)
                    < hq_core::microcompact::MICROCOMPACT_THRESHOLD,
                "page {pages} is {} bytes: the gateway would cut it",
                text.len()
            );
            seen.push_str(page["content"].as_str().unwrap());
            seen.push('\n');
            pages += 1;
            if page.get("more").is_none() {
                break;
            }
            next = page["next_start_line"].as_u64().unwrap() as usize;
            assert!(pages < 40, "paging did not end");
        }
        assert_eq!(seen, body, "every line, once, in order");
        assert!(pages > 4, "{pages}");
    }

    /// A line longer than a page is paged by character, so none of it is dropped.
    #[tokio::test]
    async fn one_enormous_line_is_read_across_pages_by_column() {
        let (dir, vault) = vault();
        let rel = "Notebooks/blob.md";
        let blob: String = (0..40_000u32)
            .map(|n| char::from(b'a' + (n % 26) as u8))
            .collect();
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        std::fs::write(dir.path().join(rel), format!("{blob}\nlast\n")).unwrap();
        let read = VaultReadTool::new(vault.clone());

        let mut got = String::new();
        let mut args = json!({"path": rel});
        for _ in 0..20 {
            let page = read.execute(args.clone()).await.unwrap();
            got.push_str(page["content"].as_str().unwrap());
            if page.get("more").is_none() {
                break;
            }
            args = json!({"path": rel, "start_line": page["next_start_line"]});
            if let Some(col) = page.get("next_start_col") {
                args["start_col"] = col.clone();
            } else {
                got.push('\n');
            }
        }
        assert_eq!(got, format!("{blob}\nlast"));
    }

    /// The properties come back with the first page only, so a read, change and write sees them.
    #[tokio::test]
    async fn the_first_page_carries_the_notes_properties_and_later_pages_do_not() {
        let (dir, vault) = vault();
        let rel = "Notebooks/props.md";
        let body: String = (1..=600)
            .map(|n| format!("line {n} with some words in it\n"))
            .collect();
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        std::fs::write(
            dir.path().join(rel),
            format!("---\ntitle: Props\naudience: private\n---\n\n{body}"),
        )
        .unwrap();
        let read = VaultReadTool::new(vault.clone());
        let first = read.execute(json!({"path": rel})).await.unwrap();
        assert_eq!(first["frontmatter"]["audience"], "private");
        let later = read
            .execute(json!({"path": rel, "start_line": 300}))
            .await
            .unwrap();
        assert!(later.get("frontmatter").is_none());
        let off = read
            .execute(json!({"path": rel, "include_frontmatter": false}))
            .await
            .unwrap();
        assert!(off.get("frontmatter").is_none());
    }
}
