//! `notify_owner`: lets HQ, and any agent reaching HQ over MCP, put a notification in the
//! owner's inbox. The web server pushes it to every browser that turned Web Push on
//! (`docs/WEB_PUSH.md`) and the phone app shows it. Chat relays (Telegram, Discord) carry chat
//! only, never notifications. The tool only writes the inbox row, so it works from any process
//! sharing the vault database, and holds no push keys itself.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use chrono::{Duration, Utc};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use serde_json::{Value, json};

use crate::registry::{HqTool, ToolPolicy};

/// Inbox source of the notifications this tool sends.
pub const NOTIFY_SOURCE: &str = "agent_notify";

/// Inbox source of a notification a helper session sent (the gateway named the session). The
/// owner hears from HQ, not from helpers: it lands among the helpers' own traffic and is never
/// pushed. Keep in step with `hq_db::inbox_prefs::Topic::of_source`.
pub const HELPER_NOTIFY_SOURCE: &str = "helper_notify";

const MAX_TITLE_CHARS: usize = 120;
const MAX_BODY_CHARS: usize = 2000;
const MAX_LINK_CHARS: usize = 512;
const MAX_DEDUP_CHARS: usize = 200;
/// Dedup keys HQ's own items use and the inbox reads meaning from: a new device's sign-in item is
/// `device-sign-in:<device id>` (`hq_web::device_auth`), shown with It was me and Sign it out.
/// An agent's notification may not take one, so it cannot pass as that card.
/// The session supervisor's block alerts, finish notices and day digest are reserved too, so a
/// model cannot take a key and suppress the alert HQ raises for a blocked helper.
pub const RESERVED_DEDUP_PREFIXES: &[&str] = &[
    "device-sign-in:",
    "edge-worker-dispatch",
    "session-blocked-",
    "session-finished-",
    "fleet-digest-",
    "sandbox-grant:",
];

pub fn create_notify_tools(
    db: Arc<Database>,
    vault_path: PathBuf,
    config: Option<&hq_core::config::HqConfig>,
) -> Vec<Box<dyn HqTool>> {
    let push = config.map(|c| c.web_push.clone()).unwrap_or_default();
    vec![Box::new(NotifyOwnerTool {
        db,
        vault_path,
        max_per_hour: push.max_agent_per_hour,
        push_enabled: push.enabled,
    })]
}

pub struct NotifyOwnerTool {
    db: Arc<Database>,
    vault_path: PathBuf,
    max_per_hour: u32,
    push_enabled: bool,
}

impl NotifyOwnerTool {
    pub fn new(
        db: Arc<Database>,
        vault_path: PathBuf,
        max_per_hour: u32,
        push_enabled: bool,
    ) -> Self {
        Self {
            db,
            vault_path,
            max_per_hour,
            push_enabled,
        }
    }
}

#[derive(Debug)]
struct Notice {
    title: String,
    body: String,
    link: Option<String>,
    /// A vault file to hand over, still to be checked against the vault.
    file: Option<String>,
    dedup_key: Option<String>,
}

/// The gateway sets `_hq_caller_session` (`harness_session::CALLER_SESSION_ARG`, a higher layer
/// than this module) only once a session proved itself with its token; a caller cannot supply it.
fn from_helper_session(args: &Value) -> bool {
    args.get("_hq_caller_session")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn parse(args: &Value) -> Result<Notice> {
    let Some(title) = str_arg(args, "title") else {
        bail!("title is required");
    };
    if title.chars().count() > MAX_TITLE_CHARS {
        bail!("title is longer than {MAX_TITLE_CHARS} characters; put the detail in body");
    }
    let body = str_arg(args, "body").unwrap_or_default();
    if body.chars().count() > MAX_BODY_CHARS {
        bail!("body is longer than {MAX_BODY_CHARS} characters; link to a note or task instead");
    }
    let link = str_arg(args, "link").map(check_link).transpose()?;
    let dedup_key = str_arg(args, "dedup_key").map(str::to_string);
    if dedup_key
        .as_ref()
        .is_some_and(|k| k.chars().count() > MAX_DEDUP_CHARS)
    {
        bail!("dedup_key is longer than {MAX_DEDUP_CHARS} characters");
    }
    if let Some(key) = &dedup_key {
        let lower = key.to_ascii_lowercase();
        if let Some(prefix) = RESERVED_DEDUP_PREFIXES
            .iter()
            .find(|p| lower.starts_with(*p))
        {
            bail!("dedup_key may not start with {prefix:?}, which HQ keeps for its own items");
        }
    }
    Ok(Notice {
        title: title.to_string(),
        body: body.to_string(),
        link,
        file: str_arg(args, "file").map(str::to_string),
        dedup_key,
    })
}

/// A link must be a path on HQ's own web app. A full URL is refused, so a session steered by
/// text it read cannot put a phishing link on the owner's lock screen.
fn check_link(link: &str) -> Result<String> {
    let same_origin_path = link.starts_with('/')
        && !link.starts_with("//")
        && !link.contains('\\')
        && !link.chars().any(|c| c.is_control() || c.is_whitespace());
    if !same_origin_path {
        bail!("link must be a path in the HQ web app, such as /tasks or /chat?thread=<id>");
    }
    if link.chars().count() > MAX_LINK_CHARS {
        bail!("link is longer than {MAX_LINK_CHARS} characters");
    }
    Ok(link.to_string())
}

#[async_trait]
impl HqTool for NotifyOwnerTool {
    fn name(&self) -> &str {
        "notify_owner"
    }

    fn description(&self) -> &str {
        "Send the owner a notification: it lands in the HQ web inbox and is pushed to every \
         phone or browser that turned on push notifications, even with HQ closed. Use it when \
         something finished, failed or needs the owner, not for progress chatter. Optional \
         link opens a page of the web app (a path like /tasks). file hands over a finished \
         export (a vault path such as Exports/2026-12/report.xlsx): the owner opens or saves it \
         from the inbox item, and the push says only that a file is ready. It never goes to a \
         chat (Telegram or Discord). Rate-limited per hour."
    }

    fn category(&self) -> &str {
        "notifications"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("push notification, alert the owner, notify phone, ping me when done")
    }

    fn is_destructive(&self) -> bool {
        false
    }

    fn tool_policy(&self) -> ToolPolicy {
        ToolPolicy::Weak
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "notify_owner reaches the owner's phone. Send one when work they are waiting on \
             finishes or fails, or when you need them; never for routine progress. Lead the \
             title with the outcome (\"Deploy finished\", \"Tests failing on main\"). Give a \
             dedup_key naming the event when the same alert could repeat.",
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "title": {
                    "type": "string",
                    "description": "Short headline, at most 120 characters. Lead with the outcome."
                },
                "body": {
                    "type": "string",
                    "description": "Detail, at most 2000 characters. The push shows the first line or two."
                },
                "link": {
                    "type": "string",
                    "description": "Page of the HQ web app to open on tap: a path such as /tasks, /notifications or /chat?thread=<id>. Full URLs are refused."
                },
                "file": {
                    "type": "string",
                    "description": "A finished file in the vault to hand over, as a path from the vault root, such as Exports/2026-12/report.xlsx (xlsx, docx, pptx, pdf, csv or an image). The owner opens or saves it from the inbox item; the push never names it."
                },
                "dedup_key": {
                    "type": "string",
                    "description": "Names the event. A second notification with a key that is still in the inbox, or that the owner dismissed, is dropped."
                }
            },
            "required": ["title"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let mut notice = parse(&args)?;
        if let Some(file) = notice.file.take() {
            notice.file = Some(crate::deliver::checked_vault_file(&self.vault_path, &file)?);
        }
        let db = self.db.clone();
        let max = self.max_per_hour as usize;
        let push_enabled = self.push_enabled;
        let from_helper = from_helper_session(&args);
        tokio::task::spawn_blocking(move || {
            if let Some(key) = &notice.dedup_key
                && let Some(existing) =
                    hq_db::value_items::find_active_by_dedup(&db, ValueKind::Fyi, key)?
            {
                return Ok(json!({
                    "sent": false,
                    "deduplicated": true,
                    "id": existing.id,
                    "note": "a notification with this dedup_key is already in the inbox or was dismissed",
                }));
            }
            let since = Utc::now() - Duration::hours(1);
            let recent = hq_db::value_items::count_from_sources_since(
                &db,
                &[NOTIFY_SOURCE, HELPER_NOTIFY_SOURCE],
                &since,
            )?;
            if recent >= max {
                bail!(
                    "notify_owner limit reached: {recent} notifications in the last hour (web_push.max_agent_per_hour is {max}). Wait, or fold this into one summary later."
                );
            }
            let source = if from_helper {
                HELPER_NOTIFY_SOURCE
            } else {
                NOTIFY_SOURCE
            };
            let mut item = ValueItem::new(source, ValueKind::Fyi, notice.title, notice.body);
            if let Some(link) = notice.link {
                item = item.with_link(link);
            }
            if let Some(file) = notice.file {
                item = item.with_file(file);
            }
            if let Some(key) = notice.dedup_key {
                item = item.with_dedup_key(key);
            }
            hq_db::value_items::emit(&db, &item)?;
            Ok(json!({
                "sent": true,
                "id": item.id,
                "push": if from_helper {
                    "not pushed: the owner hears from HQ, not from helpers. It is with the helpers' own notices, and HQ's chat relays what needs them."
                } else if push_enabled {
                    "queued for every subscribed device"
                } else {
                    "off on this server (web_push.enabled); the notification is in the web inbox"
                },
            }))
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(max: u32) -> (NotifyOwnerTool, Arc<Database>) {
        let (tool, db, _vault) = tool_in_vault(max);
        (tool, db)
    }

    fn tool_in_vault(max: u32) -> (NotifyOwnerTool, Arc<Database>, tempfile::TempDir) {
        let vault = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open_memory().unwrap());
        let tool = NotifyOwnerTool::new(db.clone(), vault.path().to_path_buf(), max, true);
        (tool, db, vault)
    }

    fn write(vault: &tempfile::TempDir, rel: &str, bytes: &[u8]) {
        let path = vault.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn inbox(db: &Database) -> Vec<ValueItem> {
        hq_db::value_items::list_by_state(db, hq_core::types::ValueState::Pending).unwrap()
    }

    #[tokio::test]
    async fn writes_an_inbox_item_with_its_link() {
        let (tool, db) = tool(5);
        let out = tool
            .execute(json!({"title": "Deploy finished", "body": "v1.2 is live", "link": "/tasks"}))
            .await
            .unwrap();
        assert_eq!(out["sent"], true);
        let items = inbox(&db);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].source_task, NOTIFY_SOURCE);
        assert_eq!(items[0].title, "Deploy finished");
        assert_eq!(items[0].link.as_deref(), Some("/tasks"));
    }

    #[tokio::test]
    async fn a_helpers_notification_is_the_helpers_own_traffic_and_never_pushed() {
        let (tool, db) = tool(5);
        let out = tool
            .execute(json!({"title": "Tests done", "_hq_caller_session": "hs-1"}))
            .await
            .unwrap();
        assert_eq!(out["sent"], true);
        assert!(out["push"].as_str().unwrap().starts_with("not pushed"));
        let items = inbox(&db);
        assert_eq!(items[0].source_task, HELPER_NOTIFY_SOURCE);
        assert_eq!(
            hq_db::inbox_prefs::Topic::of_source(&items[0].source_task),
            hq_db::inbox_prefs::Topic::Helpers
        );
        // The owner's own agents (no attested session) still reach the phone.
        tool.execute(json!({"title": "Deploy finished"}))
            .await
            .unwrap();
        assert!(inbox(&db).iter().any(|i| i.source_task == NOTIFY_SOURCE));
    }

    #[tokio::test]
    async fn a_helpers_notifications_count_against_the_same_hourly_limit() {
        let (tool, _db) = tool(2);
        tool.execute(json!({"title": "a", "_hq_caller_session": "hs-1"}))
            .await
            .unwrap();
        tool.execute(json!({"title": "b"})).await.unwrap();
        assert!(tool.execute(json!({"title": "c"})).await.is_err());
    }

    #[tokio::test]
    async fn a_tool_cannot_mark_its_item_owner_only() {
        let (tool, db) = tool(5);
        tool.execute(json!({
            "title": "Please look", "body": "b", "owner_only": true, "_hq_owner_only": true,
            "source_group": "you", "kind": "proposal"
        }))
        .await
        .unwrap();
        let items = inbox(&db);
        assert_eq!(items.len(), 1);
        assert!(!items[0].owner_only, "only the runtime sets owner_only");
    }

    #[tokio::test]
    async fn a_model_cannot_take_the_key_of_a_block_alert_or_a_digest() {
        for key in [
            "session-blocked-hs-1-3",
            "Session-Finished-x",
            "fleet-digest-2026-11-12",
        ] {
            let (tool, db) = tool(5);
            let out = tool
                .execute(json!({"title": "t", "body": "b", "dedup_key": key}))
                .await;
            assert!(out.is_err(), "{key} must be refused");
            assert!(inbox(&db).is_empty());
        }
    }

    #[tokio::test]
    async fn refuses_links_off_the_web_app() {
        let (tool, db) = tool(5);
        for link in [
            "https://example.com/login",
            "//example.com/x",
            "/\\example.com",
            "javascript:alert(1)",
            "tasks",
            "/a b",
        ] {
            assert!(
                tool.execute(json!({"title": "t", "link": link}))
                    .await
                    .is_err(),
                "{link}"
            );
        }
        assert!(inbox(&db).is_empty());
        assert!(
            tool.execute(json!({"title": "t", "link": "/chat?thread=abc"}))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn needs_a_title_and_bounds_its_lengths() {
        let (tool, _) = tool(5);
        assert!(tool.execute(json!({"body": "x"})).await.is_err());
        assert!(tool.execute(json!({"title": "  "})).await.is_err());
        let long = "x".repeat(MAX_TITLE_CHARS + 1);
        assert!(tool.execute(json!({"title": long})).await.is_err());
        let long = "x".repeat(MAX_BODY_CHARS + 1);
        assert!(
            tool.execute(json!({"title": "t", "body": long}))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn a_dedup_key_hq_keeps_for_its_own_items_is_refused() {
        let (tool, db) = tool(5);
        for key in ["device-sign-in:abc", "Device-Sign-In:abc"] {
            let err = tool
                .execute(json!({"title": "A new sign-in to your HQ", "dedup_key": key}))
                .await
                .unwrap_err();
            assert!(err.to_string().contains("device-sign-in:"), "{err}");
        }
        assert!(inbox(&db).is_empty());
        assert!(
            tool.execute(json!({"title": "t", "dedup_key": "device-sign-in-report"}))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn a_repeated_dedup_key_is_dropped() {
        let (tool, db) = tool(5);
        let args = json!({"title": "CI red on main", "dedup_key": "ci-main-2026-10-12"});
        assert_eq!(tool.execute(args.clone()).await.unwrap()["sent"], true);
        let again = tool.execute(args).await.unwrap();
        assert_eq!(again["sent"], false);
        assert_eq!(again["deduplicated"], true);
        assert_eq!(inbox(&db).len(), 1);
    }

    #[tokio::test]
    async fn stops_at_the_hourly_limit() {
        let (tool, db) = tool(2);
        for i in 0..2 {
            tool.execute(json!({"title": format!("n{i}")}))
                .await
                .unwrap();
        }
        let err = tool
            .execute(json!({"title": "one too many"}))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("limit"), "{err}");
        assert_eq!(inbox(&db).len(), 2);
    }

    #[tokio::test]
    async fn an_export_rides_on_the_item() {
        let (tool, db, vault) = tool_in_vault(5);
        write(&vault, "Exports/2026-12/week.xlsx", b"PK");
        let out = tool
            .execute(json!({"title": "Weekly sheet is ready", "file": "Exports/2026-12/week.xlsx"}))
            .await
            .unwrap();
        assert_eq!(out["sent"], true);
        assert_eq!(
            inbox(&db)[0].artifact_path.as_deref(),
            Some("Exports/2026-12/week.xlsx")
        );
    }

    #[tokio::test]
    async fn a_file_outside_the_deliverable_set_is_refused() {
        let (tool, db, vault) = tool_in_vault(5);
        write(&vault, "Exports/2026-12/ok.pdf", b"%PDF");
        write(&vault, "_system/IDENTITY.xlsx", b"PK");
        write(&vault, "Notebooks/plan.md", b"# plan");
        write(&vault, "Notebooks/run.sh", b"echo");
        for file in [
            "_system/IDENTITY.xlsx",
            "Notebooks/plan.md",
            "Notebooks/run.sh",
            "../outside.pdf",
            "/etc/passwd",
            "Exports/2026-12/missing.pdf",
            "Exports",
        ] {
            assert!(
                tool.execute(json!({"title": "t", "file": file}))
                    .await
                    .is_err(),
                "{file}"
            );
        }
        assert!(inbox(&db).is_empty(), "a refused file leaves no item");
        assert!(
            tool.execute(json!({"title": "t", "file": "./Exports/2026-12/ok.pdf"}))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn a_file_cannot_be_smuggled_in_through_a_symlink() {
        let (tool, _db, vault) = tool_in_vault(5);
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.pdf"), b"%PDF").unwrap();
        std::fs::create_dir_all(vault.path().join("Exports")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                outside.path().join("secret.pdf"),
                vault.path().join("Exports/link.pdf"),
            )
            .unwrap();
            assert!(
                tool.execute(json!({"title": "t", "file": "Exports/link.pdf"}))
                    .await
                    .is_err()
            );
        }
    }
}
