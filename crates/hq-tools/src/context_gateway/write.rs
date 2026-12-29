//! `context_note_write`: how a helper adds to the vault. A helper reads through `context_read`,
//! which opens exactly what its task names, and until this tool it could not put anything back, so
//! a critique or a research summary stayed in the helper's own folder for the owner to copy by hand.
//!
//! The rule is small on purpose. A helper may
//!
//! - **create** a new note beside the notes its task names (the same folder), or anywhere inside a
//!   folder its task names. The note must not exist: nothing is ever overwritten, replaced or
//!   deleted, and a name that is taken is refused, not suffixed;
//! - **append** a dated section to a note its task names, or to a note this task's helpers created
//!   (they carry `hq_helper_task` in their frontmatter). The original text and frontmatter stay as
//!   they were.
//!
//! Everything else is refused, with the folders that would have been accepted. The session and its
//! task come only from the id the gateway attested (a model cannot name either), the protected
//! folders are out for the same reason they are out for reads (`SourceId`), the size and the number
//! of notes per task are bounded, every write is on the retrieval trail the owner reads and as a
//! comment on the task, and provenance records the helper as the writer. A helper's note is a new
//! note, never an edit of the owner's text, so reviewing it costs the owner one read.

use std::path::Path;

use anyhow::Result;
use chrono::{DateTime, Utc};
use hq_core::types::Note;
use hq_db::context_audit::{self, AuditRow, TrailRow};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::tools::{NO_SESSION, REFUSAL_NOTE, Shared, unavailable};
use super::{Caps, DbGrantResolver, GrantResolver, SessionGrant, SourceId, Unavailable};
use crate::harness_session::caller_session;
use hq_tool_api::registry::HqTool;

/// Frontmatter keys that mark a note a helper made, and for which task.
const FM_TASK: &str = "hq_helper_task";
const FM_SESSION: &str = "hq_helper_session";

/// Characters of body per call.
pub const MAX_CONTENT_CHARS: usize = 40_000;
const MAX_TITLE_CHARS: usize = 160;
const MAX_PATH_CHARS: usize = 220;
const MAX_TAGS: usize = 8;
/// New notes one task may have created in all. Appends do not count; they are bounded by size and
/// the shared rate limit.
pub const MAX_NEW_NOTES_PER_TASK: usize = 12;

const OP_CREATE: &str = "note_create";
const OP_APPEND: &str = "note_append";

#[derive(Deserialize)]
struct WriteArgs {
    #[serde(default)]
    action: Option<String>,
    path: String,
    #[serde(default)]
    title: Option<String>,
    content: String,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Create,
    Append,
}

/// Why a write was not made. Shown to the helper as text, so each says what would work.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    Invalid(String),
    OutsideScope { folders: Vec<String> },
    Exists,
    NotAppendable { notes: Vec<String> },
    Missing,
    TooMany,
}

impl Refusal {
    fn message(&self) -> String {
        match self {
            Self::Invalid(why) => why.clone(),
            Self::OutsideScope { folders } if folders.is_empty() => {
                "your task names no folder you may add notes to (a note at the top of the vault has no folder of its own); \
                 put the result in a task comment and say where it belongs"
                    .into()
            }
            Self::OutsideScope { folders } => format!(
                "a new note has to go into a folder your task names or beside a note it names: {}",
                folders.join(", ")
            ),
            Self::Exists => {
                "a note is already there and is never overwritten; choose another name, or append to it if your task names it"
                    .into()
            }
            Self::NotAppendable { notes } if notes.is_empty() => {
                "you may append only to a note your task names or one your task's helpers created; there is none to append to, \
                 so create a new note instead"
                    .into()
            }
            Self::NotAppendable { notes } => format!(
                "you may append only to a note your task names or one your task's helpers created: {}; \
                 create a new note for anything else",
                notes.join(", ")
            ),
            Self::Missing => "there is no note at that path to append to".into(),
            Self::TooMany => format!(
                "this task already has {MAX_NEW_NOTES_PER_TASK} new notes from its helpers; \
                 append to one of them instead, or say in a task comment what else is needed"
            ),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for Refusal {}

/// A folder on disk, or one not made yet: a task's own folder exists from its first note. A note
/// path always has an extension.
fn is_folder(vault: &Path, entry: &SourceId) -> bool {
    let path = vault.join(entry.as_str());
    path.is_dir() || (!path.exists() && path.extension().is_none())
}

/// The folder part of a vault path, `None` for a note at the top of the vault.
fn parent_of(path: &str) -> Option<&str> {
    path.rsplit_once('/').map(|(parent, _)| parent)
}

/// The folders a new note may go into: each named folder, and the folder each named note sits in.
fn create_folders(vault: &Path, scope: &[SourceId]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in scope {
        let folder = if is_folder(vault, entry) {
            Some(entry.as_str())
        } else {
            parent_of(entry.as_str())
        };
        if let Some(folder) = folder
            && !out.iter().any(|f| f == folder)
        {
            out.push(folder.to_string());
        }
    }
    out
}

/// Whether a new note at `id` is in a place the task opens: inside a named folder, or directly
/// beside a named note.
fn may_create(vault: &Path, scope: &[SourceId], id: &SourceId) -> bool {
    let Some(parent) = parent_of(id.as_str()) else {
        return false;
    };
    scope.iter().any(|entry| {
        if is_folder(vault, entry) {
            id.is_inside(entry)
        } else {
            parent_of(entry.as_str()) == Some(parent)
        }
    })
}

/// Whether the task's own helpers made the note at `id` (the key sits in its leading frontmatter).
fn made_by_task(note: &Note, task_id: &str) -> bool {
    note.frontmatter
        .get(FM_TASK)
        .and_then(serde_yaml::Value::as_str)
        .is_some_and(|t| t == task_id)
}

fn may_append(
    vault: &Path,
    scope: &[SourceId],
    id: &SourceId,
    existing: &Note,
    task_id: &str,
) -> bool {
    scope
        .iter()
        .any(|entry| entry.as_str() == id.as_str() && !is_folder(vault, entry))
        || made_by_task(existing, task_id)
}

fn clean_title(raw: Option<&str>, path: &str) -> String {
    let given = raw.map(str::trim).filter(|t| !t.is_empty());
    let from_path = || {
        let file = path.rsplit('/').next().unwrap_or(path);
        file.strip_suffix(".md").unwrap_or(file).replace('-', " ")
    };
    given
        .map(str::to_string)
        .unwrap_or_else(from_path)
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE_CHARS)
        .collect()
}

/// The body a helper sent without a leading frontmatter block: a second block would nest inside
/// the note's own.
fn body_only(content: &str) -> &str {
    match hq_core::frontmatter_utils::split_frontmatter(content.trim_start()) {
        (Some(_), body) => body.trim_start_matches(['\r', '\n']),
        (None, _) => content,
    }
}

fn check_path(raw: &str) -> Result<SourceId, Refusal> {
    if raw.chars().count() > MAX_PATH_CHARS {
        return Err(Refusal::Invalid("that path is too long".into()));
    }
    let id = SourceId::parse(raw).map_err(|_| {
        Refusal::Invalid(
            "not a vault path a helper may write (no `..`, no absolute path, no protected folder)"
                .into(),
        )
    })?;
    let hidden = id.as_str().split('/').any(|part| part.starts_with('.'));
    if !id.as_str().ends_with(".md") || hidden {
        return Err(Refusal::Invalid(
            "a note path ends in `.md` and has no hidden folder or file".into(),
        ));
    }
    Ok(id)
}

fn new_notes_so_far(db: &hq_db::Database, task_id: &str) -> usize {
    db.with_conn(|c| context_audit::counts_for_task(c, task_id))
        .map(|rows| {
            rows.iter()
                .filter(|(op, _, _)| op == OP_CREATE)
                .map(|(_, returned, _)| *returned)
                .sum()
        })
        .unwrap_or(usize::MAX)
}

fn hash_of(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

pub struct ContextNoteWriteTool {
    shared: std::sync::Arc<Shared>,
}

impl ContextNoteWriteTool {
    pub(super) fn new(shared: std::sync::Arc<Shared>) -> Self {
        Self { shared }
    }

    fn refuse(refusal: &Refusal) -> Value {
        json!({ "ok": false, "written": false, "message": refusal.message() })
    }

    fn run(&self, args: &Value, session: &str, parsed: WriteArgs, now: DateTime<Utc>) -> Value {
        let shared = &self.shared;
        let grant = match DbGrantResolver::new(&shared.db).resolve(session) {
            Ok(g) => g,
            Err(why) => return unavailable(why),
        };
        if grant.is_expired(now) {
            return unavailable(Unavailable::Expired);
        }
        if !grant.caps.contains(Caps::WRITE) {
            return Self::refuse(&Refusal::Invalid(
                "writing is not open to this session".into(),
            ));
        }
        let key = format!("{}/{}", grant.session_id, grant.task_id);
        if !shared.limiter.admit(&key, now) {
            return json!({ "ok": false, "written": false, "message": "too many context calls, try again shortly" });
        }
        let action = match parsed.action.as_deref().map(str::trim) {
            None | Some("") | Some("create") => Action::Create,
            Some("append") => Action::Append,
            Some(other) => {
                return Self::refuse(&Refusal::Invalid(format!(
                    "unknown action `{other}`: use `create` or `append`"
                )));
            }
        };
        match self.write(args, &grant, action, &parsed, now) {
            Ok(done) => done,
            Err(refusal) => Self::refuse(&refusal),
        }
    }

    fn write(
        &self,
        args: &Value,
        grant: &SessionGrant,
        action: Action,
        parsed: &WriteArgs,
        now: DateTime<Utc>,
    ) -> Result<Value, Refusal> {
        let vault = self.shared.vault.as_ref();
        let db = &self.shared.db;
        let root = vault.vault_path();
        let id = check_path(&parsed.path)?;
        let body = body_only(&parsed.content).trim();
        if body.is_empty() {
            return Err(Refusal::Invalid("there is nothing to write".into()));
        }
        if body.chars().count() > MAX_CONTENT_CHARS {
            return Err(Refusal::Invalid(format!(
                "that is more than {MAX_CONTENT_CHARS} characters; split it across notes"
            )));
        }
        let scope = &grant.scope.allow_prefixes;
        let rel = id.as_str().to_string();
        let day = now.format("%Y-%m-%d").to_string();
        let db_arc = Some(&self.shared.db);

        let written_text = match action {
            Action::Create => {
                if !may_create(root, scope, &id) {
                    return Err(Refusal::OutsideScope {
                        folders: create_folders(root, scope),
                    });
                }
                if new_notes_so_far(db, &grant.task_id) >= MAX_NEW_NOTES_PER_TASK {
                    return Err(Refusal::TooMany);
                }
                let title = clean_title(parsed.title.as_deref(), &rel);
                let tags: Vec<String> = parsed
                    .tags
                    .iter()
                    .map(|t| t.trim().trim_start_matches('#').to_string())
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_whitespace))
                    .take(MAX_TAGS)
                    .collect();
                let mut frontmatter = std::collections::HashMap::new();
                frontmatter.insert("title".into(), serde_yaml::Value::String(title.clone()));
                frontmatter.insert(
                    FM_TASK.into(),
                    serde_yaml::Value::String(grant.task_id.clone()),
                );
                frontmatter.insert(
                    FM_SESSION.into(),
                    serde_yaml::Value::String(grant.session_id.clone()),
                );
                frontmatter.insert("created".into(), serde_yaml::Value::String(day.clone()));
                let note = Note {
                    title: title.clone(),
                    content: body.to_string(),
                    path: rel.clone(),
                    frontmatter,
                    note_type: None,
                    tags: tags.clone(),
                    pinned: false,
                    source: None,
                    embedding_status: None,
                    created_at: None,
                    updated_at: None,
                    modified_at: now,
                };
                let content = note.content.clone();
                crate::provenance::locked_tool_write(db_arc, root, &rel, args, || {
                    // Checked under the note's lock, so two helpers cannot both win the name.
                    if root.join(&rel).exists() {
                        return Err(Refusal::Exists.into());
                    }
                    vault.write_note(&rel, &note)?;
                    Ok(())
                })
                .map_err(refusal_from)?;
                content
            }
            Action::Append => {
                let existing = vault.read_note(&rel).map_err(|_| Refusal::Missing)?;
                if !may_append(root, scope, &id, &existing, &grant.task_id) {
                    return Err(Refusal::NotAppendable {
                        notes: appendable_notes(scope, root),
                    });
                }
                let extra = format!(
                    "## Added by a helper, {day}\n\n{body}\n\n_Helper session {} for task {}._",
                    grant.session_id, grant.task_id
                );
                let task_id = grant.task_id.clone();
                crate::provenance::locked_tool_write(db_arc, root, &rel, args, || {
                    // Read again under the lock: what is appended to is what is on disk now.
                    let current = vault.read_note(&rel)?;
                    if !may_append(root, scope, &id, &current, &task_id) {
                        return Err(Refusal::NotAppendable {
                            notes: appendable_notes(scope, root),
                        }
                        .into());
                    }
                    vault.append_to_note(&rel, &extra, None)?;
                    Ok(())
                })
                .map_err(refusal_from)?;
                extra
            }
        };

        let op = match action {
            Action::Create => OP_CREATE,
            Action::Append => OP_APPEND,
        };
        self.record(grant, op, &rel, &written_text, now);
        Ok(json!({
            "ok": true,
            "written": true,
            "action": op,
            "path": rel,
            "characters": body.chars().count(),
            "note": "The owner sees this note, and your task thread says you added it. Mention it in your final task comment."
        }))
    }

    /// The retrieval trail, the audit count and a task comment. Best effort: the note is already
    /// written, and a failed record must not make the helper write it twice.
    fn record(&self, grant: &SessionGrant, op: &str, rel: &str, text: &str, now: DateTime<Utc>) {
        let hash = hash_of(text);
        let _ = self.shared.db.with_conn(|c| {
            context_audit::record(
                c,
                &AuditRow {
                    session_id: &grant.session_id,
                    task_id: &grant.task_id,
                    mission_id: grant.mission_id.as_deref(),
                    op,
                    returned: 1,
                    denied: 0,
                },
                now,
            )?;
            context_audit::record_trail(
                c,
                &TrailRow {
                    task_id: &grant.task_id,
                    session_id: &grant.session_id,
                    op,
                    source_id: rel,
                    content_hash: &hash,
                },
                now,
            )?;
            let verb = if op == OP_CREATE {
                "added the note"
            } else {
                "appended to the note"
            };
            hq_db::tasks::add_comment(
                c,
                &grant.task_id,
                &grant.session_id,
                &format!("Helper {verb} `{rel}`."),
                None,
            )?;
            Ok(())
        });
    }
}

/// The refusal a failed locked write stands for: a name that was taken, or a note that stopped
/// being appendable between the check and the lock. Any other failure is the vault's own, kept as
/// text so the helper can report it.
fn refusal_from(error: anyhow::Error) -> Refusal {
    match error.downcast::<Refusal>() {
        Ok(refusal) => refusal,
        Err(other) => Refusal::Invalid(format!("the vault refused the write: {other}")),
    }
}

/// The notes the scope names, for an error that says what would have worked.
fn appendable_notes(scope: &[SourceId], vault: &Path) -> Vec<String> {
    scope
        .iter()
        .filter(|e| !is_folder(vault, e))
        .map(|e| e.as_str().to_string())
        .collect()
}

#[async_trait::async_trait]
impl HqTool for ContextNoteWriteTool {
    fn name(&self) -> &str {
        "context_note_write"
    }

    fn description(&self) -> &str {
        "Add to the vault from a helper: create a NEW note beside the notes your task names (or inside a folder it names), or append a dated section to a note your task names. \
         Never overwrites, replaces or deletes, never reaches protected folders; refused writes say where you may write."
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "Use `create` for a critique, summary or result (name it after the note it is about, for example `<Note>-critique.md`) and `append` only for a section on a note your task names. \
             Write plain markdown with no frontmatter. Never put a token, key or secret in a note.",
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["create", "append"], "description": "create (default): a new note that must not exist. append: add a dated section to a note your task names." },
                "path": { "type": "string", "description": "Vault-relative path ending in .md" },
                "title": { "type": "string", "description": "Title for a new note (default: from the file name)" },
                "content": { "type": "string", "description": "Markdown body, without frontmatter" },
                "tags": { "type": "array", "items": { "type": "string" }, "description": "Optional tags for a new note" }
            },
            "required": ["path", "content"]
        })
    }

    fn category(&self) -> &str {
        "context"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let Some(session) = caller_session(&args).map(str::to_string) else {
            return Ok(json!({
                "unavailable": Unavailable::NoIdentity,
                "message": NO_SESSION,
                "note": REFUSAL_NOTE,
            }));
        };
        let parsed: WriteArgs = serde_json::from_value(args.clone())
            .map_err(|e| anyhow::anyhow!("invalid arguments: {e}"))?;
        let this = Self {
            shared: self.shared.clone(),
        };
        // The vault and database calls block, so they run off the async thread.
        Ok(
            tokio::task::spawn_blocking(move || this.run(&args, &session, parsed, Utc::now()))
                .await?,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context_gateway::create_context_tools;
    use crate::harness_session::CALLER_SESSION_ARG;
    use hq_db::harness_sessions_registry::{self as registry, NewSession, Placement};
    use hq_db::tasks::{self, NewTask};
    use hq_db::{Database, context_grants, session_tokens};
    use hq_vault::VaultClient;
    use std::sync::Arc;

    const SESSION: &str = "hs-a";
    const TASK: &str = "t-1";
    const NOTE: &str = "Notebooks/Projects/Factory/README.md";
    const ORIGINAL: &str =
        "---\ntitle: Factory\ntags:\n- research\n---\n\n# Factory\n\nThe plan.\n";

    struct Fixture {
        dir: tempfile::TempDir,
        tool: Box<dyn HqTool>,
        db: Arc<Database>,
    }

    fn open_session(db: &Database, task: &str, session: &str) {
        db.with_conn(|c| {
            registry::insert(
                c,
                &NewSession {
                    id: session,
                    harness: "claude-code",
                    label: "t",
                    cwd: "/t",
                    mission_id: None,
                    placement: Placement {
                        host: "native",
                        agent_name: session,
                        workspace_id: session,
                        pane_id: session,
                    },
                    purpose: None,
                },
            )?;
            tasks::open_for_session(c, task, session, "a", "claude-code", "h", "/t")?;
            session_tokens::mint_with_ttl(c, session, Some(600)).map(|_| ())
        })
        .unwrap();
    }

    fn fixture(scope: &[&str]) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
        let db = Arc::new(Database::open_memory().unwrap());
        db.with_conn(|c| {
            tasks::create_initiative(c, "in-1", "personal", None, "Demo", "demo", "DEMO")?;
            for t in [TASK, "t-2"] {
                tasks::create_task(
                    c,
                    t,
                    "in-1",
                    &NewTask {
                        title: "x",
                        created_by: "test",
                        ..Default::default()
                    },
                )?;
            }
            Ok(())
        })
        .unwrap();
        open_session(&db, TASK, SESSION);
        let owned: Vec<String> = scope.iter().map(|s| s.to_string()).collect();
        db.with_conn(|c| context_grants::set_allow_prefixes(c, TASK, &owned))
            .unwrap();
        let tool = create_context_tools(vault, db.clone())
            .into_iter()
            .find(|t| t.name() == "context_note_write")
            .unwrap();
        let f = Fixture { dir, tool, db };
        f.file(NOTE, ORIGINAL);
        f.file("Notebooks/Projects/Factory/Other.md", "# Other\n");
        f.file("Notebooks/Projects/Elsewhere/Secret.md", "# Secret\n");
        f
    }

    impl Fixture {
        fn file(&self, rel: &str, text: &str) {
            let path = self.dir.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn text(&self, rel: &str) -> String {
            std::fs::read_to_string(self.dir.path().join(rel)).unwrap()
        }

        async fn call(&self, args: Value) -> Value {
            let mut args = args;
            args[CALLER_SESSION_ARG] = json!(SESSION);
            self.tool.execute(args).await.unwrap()
        }

        async fn create(&self, path: &str, content: &str) -> Value {
            self.call(json!({ "path": path, "title": "T", "content": content }))
                .await
        }

        async fn append(&self, path: &str, content: &str) -> Value {
            self.call(json!({ "action": "append", "path": path, "content": content }))
                .await
        }
    }

    fn refused(out: &Value) -> String {
        assert_eq!(out["ok"], false, "{out}");
        assert_eq!(out["written"], false, "{out}");
        out["message"].as_str().unwrap_or_default().to_string()
    }

    #[tokio::test]
    async fn a_critique_goes_into_a_new_note_beside_the_note_the_task_names() {
        let f = fixture(&[NOTE]);
        let path = "Notebooks/Projects/Factory/README-critique.md";
        let out = f.create(path, "# Critique\n\nToo optimistic.").await;
        assert_eq!(out["ok"], true, "{out}");
        assert_eq!(out["path"], path);

        let written = f.text(path);
        assert!(written.contains("Too optimistic."), "{written}");
        assert!(written.contains("hq_helper_task: t-1"), "{written}");
        assert!(written.contains("hq_helper_session: hs-a"), "{written}");
        assert_eq!(f.text(NOTE), ORIGINAL, "the note it is about is untouched");

        let comments =
            f.db.with_conn(|c| hq_db::tasks::list_comments(c, TASK))
                .unwrap();
        assert!(
            comments.iter().any(|c| c.body.contains(path)),
            "the task thread says the note was added"
        );
        let trail =
            f.db.with_conn(|c| context_audit::trail_for_task(c, TASK))
                .unwrap();
        assert!(
            trail
                .iter()
                .any(|r| r.source_id == path && r.op == OP_CREATE)
        );
    }

    /// A task's own folder is not on disk until its helper writes the first note.
    #[tokio::test]
    async fn the_first_note_makes_the_tasks_own_folder_and_opens_nothing_beside_it() {
        let f = fixture(&["Notebooks/Tasks/DEMO-1"]);
        let out = f
            .create("Notebooks/Tasks/Other.md", "beside the folder")
            .await;
        assert!(refused(&out).contains("Notebooks/Tasks/DEMO-1"));
        let out = f
            .create("Notebooks/Tasks/DEMO-1/Findings.md", "found it")
            .await;
        assert_eq!(out["ok"], true, "{out}");
        assert!(
            f.text("Notebooks/Tasks/DEMO-1/Findings.md")
                .contains("found it")
        );
    }

    #[tokio::test]
    async fn a_new_note_never_replaces_one_that_exists() {
        let f = fixture(&[NOTE]);
        let out = f
            .create("Notebooks/Projects/Factory/Other.md", "overwritten")
            .await;
        assert!(refused(&out).contains("never overwritten"));
        assert_eq!(f.text("Notebooks/Projects/Factory/Other.md"), "# Other\n");
        let out = f.create(NOTE, "overwritten").await;
        refused(&out);
        assert_eq!(f.text(NOTE), ORIGINAL);
    }

    #[tokio::test]
    async fn a_note_is_refused_outside_the_folders_the_task_names() {
        let f = fixture(&[NOTE]);
        for path in [
            "Notebooks/Projects/Elsewhere/New.md",
            "Notebooks/Projects/Factory/sub/New.md",
            "Notebooks/New.md",
            "Top.md",
        ] {
            let out = f.create(path, "x").await;
            assert!(
                refused(&out).contains("Notebooks/Projects/Factory"),
                "{path}: {out}"
            );
            assert!(!f.dir.path().join(path).exists(), "{path}");
        }
    }

    #[tokio::test]
    async fn protected_folders_traversal_and_odd_names_are_refused() {
        let f = fixture(&["Notebooks/Projects/Factory"]);
        for path in [
            "_system/SOUL.md",
            "skills/x/SKILL.md",
            "_data/vault.db",
            "../Outside.md",
            "/etc/x.md",
            "Notebooks/Projects/Factory/../Elsewhere/X.md",
            "Notebooks/Projects/Factory/.hidden.md",
            "Notebooks/Projects/Factory/script.sh",
            "Notebooks/Projects/Factory/",
        ] {
            let out = f.create(path, "x").await;
            refused(&out);
        }
        assert_eq!(
            f.text("Notebooks/Projects/Elsewhere/Secret.md"),
            "# Secret\n"
        );
    }

    #[tokio::test]
    async fn a_named_folder_takes_new_notes_at_any_depth_but_no_appends_to_old_ones() {
        let f = fixture(&["Notebooks/Projects/Factory"]);
        let out = f
            .create("Notebooks/Projects/Factory/deep/er/Summary.md", "ok")
            .await;
        assert_eq!(out["ok"], true, "{out}");
        let out = f.append(NOTE, "more").await;
        assert!(refused(&out).contains("task's helpers created"));
        assert_eq!(f.text(NOTE), ORIGINAL);
        // A note the task's own helpers made can grow.
        let out = f
            .append(
                "Notebooks/Projects/Factory/deep/er/Summary.md",
                "second pass",
            )
            .await;
        assert_eq!(out["ok"], true, "{out}");
        assert!(
            f.text("Notebooks/Projects/Factory/deep/er/Summary.md")
                .contains("second pass")
        );
    }

    #[tokio::test]
    async fn an_append_adds_a_dated_section_and_leaves_the_rest_as_it_was() {
        let f = fixture(&[NOTE]);
        let out = f.append(NOTE, "Critique: too optimistic.").await;
        assert_eq!(out["ok"], true, "{out}");
        let after = f.text(NOTE);
        assert!(after.contains("The plan."), "{after}");
        assert!(after.contains("Critique: too optimistic."), "{after}");
        assert!(after.contains("Added by a helper"), "{after}");
        assert!(after.contains("hs-a"), "{after}");
        // The vault rewrites a note's frontmatter in its own key order, as it does for every append.
        assert!(
            after.starts_with("---\n") && after.contains("title: Factory"),
            "{after}"
        );
        assert!(after.contains("- research"), "{after}");
        assert_eq!(after.matches("title: Factory").count(), 1, "{after}");
    }

    #[tokio::test]
    async fn an_append_to_a_note_the_task_does_not_name_or_that_is_missing_is_refused() {
        let f = fixture(&[NOTE]);
        let out = f.append("Notebooks/Projects/Factory/Other.md", "x").await;
        assert!(refused(&out).contains("README.md"));
        assert_eq!(f.text("Notebooks/Projects/Factory/Other.md"), "# Other\n");
        let out = f.append("Notebooks/Projects/Factory/Nope.md", "x").await;
        assert!(refused(&out).contains("no note"));
        let out = f
            .append("Notebooks/Projects/Elsewhere/Secret.md", "x")
            .await;
        refused(&out);
        assert_eq!(
            f.text("Notebooks/Projects/Elsewhere/Secret.md"),
            "# Secret\n"
        );
    }

    #[tokio::test]
    async fn a_note_another_tasks_helper_made_is_not_appendable() {
        let f = fixture(&[NOTE, "Notebooks/Projects/Factory/Other.md"]);
        f.file(
            "Notebooks/Projects/Factory/Theirs.md",
            "---\nhq_helper_task: t-2\n---\n\nbody\n",
        );
        let out = f.append("Notebooks/Projects/Factory/Theirs.md", "x").await;
        refused(&out);
        assert!(
            !f.text("Notebooks/Projects/Factory/Theirs.md")
                .contains("x\n")
        );
    }

    #[tokio::test]
    async fn leading_frontmatter_in_the_body_does_not_nest_inside_the_notes_own() {
        let f = fixture(&[NOTE]);
        let path = "Notebooks/Projects/Factory/Nested.md";
        let out = f
            .create(
                path,
                "---\nhq_helper_task: t-9\npinned: true\n---\n\nreal body",
            )
            .await;
        assert_eq!(out["ok"], true, "{out}");
        let text = f.text(path);
        assert!(text.contains("real body"));
        assert_eq!(
            text.matches("---").count(),
            2,
            "one frontmatter block: {text}"
        );
        assert!(!text.contains("t-9") && !text.contains("pinned"), "{text}");
    }

    #[tokio::test]
    async fn empty_and_oversize_bodies_are_refused() {
        let f = fixture(&[NOTE]);
        refused(&f.create("Notebooks/Projects/Factory/E.md", "  \n ").await);
        let big = "x".repeat(MAX_CONTENT_CHARS + 1);
        refused(&f.create("Notebooks/Projects/Factory/B.md", &big).await);
        assert!(
            !f.dir
                .path()
                .join("Notebooks/Projects/Factory/B.md")
                .exists()
        );
    }

    #[tokio::test]
    async fn one_task_can_only_create_so_many_notes() {
        let f = fixture(&[NOTE]);
        for i in 0..MAX_NEW_NOTES_PER_TASK {
            let out = f
                .create(&format!("Notebooks/Projects/Factory/N{i}.md"), "x")
                .await;
            assert_eq!(out["ok"], true, "{i}: {out}");
        }
        let out = f.create("Notebooks/Projects/Factory/Last.md", "x").await;
        assert!(refused(&out).contains("already has"));
    }

    #[tokio::test]
    async fn a_call_without_a_proven_session_writes_nothing_whatever_it_names() {
        let f = fixture(&[NOTE]);
        let out = f
            .tool
            .execute(json!({
                "path": "Notebooks/Projects/Factory/X.md", "content": "x",
                "task_id": "t-1", "session_id": SESSION, "allow_prefixes": ["Notebooks"]
            }))
            .await
            .unwrap();
        assert_eq!(out["unavailable"], "no_identity");
        assert!(
            !f.dir
                .path()
                .join("Notebooks/Projects/Factory/X.md")
                .exists()
        );
    }

    #[tokio::test]
    async fn a_session_whose_task_opens_no_notes_cannot_write() {
        let f = fixture(&[NOTE]);
        f.db.with_conn(|c| {
            c.execute("DELETE FROM task_context_scope", [])?;
            Ok(())
        })
        .unwrap();
        let out = f.create("Notebooks/Projects/Factory/X.md", "x").await;
        assert_eq!(out["unavailable"], "unmarked");
        assert!(
            !f.dir
                .path()
                .join("Notebooks/Projects/Factory/X.md")
                .exists()
        );
    }

    #[tokio::test]
    async fn a_note_at_the_top_of_the_vault_opens_no_folder_to_write_in() {
        let f = fixture(&["Todo.md"]);
        f.file("Todo.md", "# Todo\n");
        let out = f.create("Notebooks/New.md", "x").await;
        assert!(refused(&out).contains("no folder"), "{out}");
        let out = f.append("Todo.md", "- a helper's line").await;
        assert_eq!(out["ok"], true, "{out}");
    }

    #[tokio::test]
    async fn the_written_note_is_recorded_as_the_helpers_in_provenance() {
        let f = fixture(&[NOTE]);
        let path = "Notebooks/Projects/Factory/Prov.md";
        f.create(path, "x").await;
        let who: Option<String> = f
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT session_id FROM note_provenance WHERE path = ?1 ORDER BY rowid DESC LIMIT 1",
                    [path],
                    |r| r.get(0),
                )
                .ok())
            })
            .unwrap();
        assert_eq!(who.as_deref(), Some(SESSION));
    }
}
