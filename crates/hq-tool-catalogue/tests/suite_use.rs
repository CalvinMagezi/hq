//! A sheet, a document and a deck made, changed and exported by the real office tools: the files
//! must be what they claim, and each must count for its own capability and no other. Everything
//! written is made up.
#![cfg(feature = "suite")]

use std::path::Path;
use std::sync::Arc;

use hq_core::config::HqConfig;
use hq_core::self_management::Provenance;
use hq_db::Database;
use hq_db::tool_usage::{ORIGIN_NATIVE_CHAT, ToolCallRecord, record_call};
use hq_tool_catalogue::{ChatTurn, FileState, ToolServices, build_tools};
use hq_tools::capabilities::operation::TurnWork;
use hq_tools::capabilities::review::{State, review};
use hq_tools::capabilities::{Install, catalog, resolve, used_tools};
use hq_tools_coding::file_edit::{FileHistory, FileStateCache};
use serde_json::{Value, json};

struct Owner {
    vault: tempfile::TempDir,
    db: Arc<Database>,
    tools: Vec<Box<dyn hq_tool_api::registry::HqTool>>,
    work: TurnWork,
}

impl Owner {
    fn new() -> Self {
        let vault = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open_memory().unwrap());
        let config = HqConfig {
            vault_path: vault.path().to_path_buf(),
            ..HqConfig::default()
        };
        let tools = build_tools(&ToolServices::chat(
            vault.path(),
            Some(db.clone()),
            &config,
            ChatTurn {
                identity: None,
                provenance: Provenance::OwnerTyped,
                allowed: Vec::new(),
            },
            "suite-use",
            FileState {
                cache: FileStateCache::default(),
                history: FileHistory::default(),
            },
        ));
        Self {
            vault,
            db,
            tools,
            work: TurnWork::default(),
        }
    }

    /// Runs a tool and records the call the way a chat turn does.
    async fn call(&self, name: &str, args: Value) -> Value {
        let tool = self.tools.iter().find(|t| t.name() == name).unwrap();
        let answer = tool
            .execute(args.clone())
            .await
            .unwrap_or_else(|e| panic!("{name} {args}: {e:#}"));
        let operation = self.work.operation(name, &args, &answer.to_string(), true);
        self.db
            .with_conn(|c| {
                record_call(
                    c,
                    &ToolCallRecord {
                        tool_name: name,
                        agent_name: hq_db::adoption::OWNER_AGENT,
                        session_id: "suite-use",
                        origin: ORIGIN_NATIVE_CHAT,
                        success: true,
                        error_class: None,
                        duration_ms: 1,
                        result_bytes: 1,
                        error_msg: None,
                        operation: operation.as_deref(),
                        at: chrono::Utc::now().timestamp(),
                    },
                )
            })
            .unwrap();
        answer
    }

    async fn export(&self, note: &Value, format: &str) -> Vec<u8> {
        let out = self
            .call("office_export", json!({"path": note, "format": format}))
            .await;
        read(self.vault.path(), &out["files"][0]["path"])
    }

    fn used(&self) -> Vec<String> {
        let offers = resolve(
            catalog(),
            &Install {
                model: true,
                ocr: true,
                email: true,
                helpers: true,
            },
            &|_: &str| true,
            &used_tools(&self.db),
        );
        let now = chrono::Utc::now().timestamp();
        let r = self.db.with_conn(|c| review(c, now, &offers)).unwrap();
        r.items
            .into_iter()
            .filter(|i| i.state == State::OneDay || i.state == State::Repeated)
            .map(|i| i.id)
            .collect()
    }
}

fn read(vault: &Path, path: &Value) -> Vec<u8> {
    std::fs::read(vault.join(path.as_str().unwrap())).unwrap()
}

/// A zip names its parts in the clear, so this tells a workbook from a document without a
/// zip reader.
fn holds(file: &[u8], part: &str) -> bool {
    file.starts_with(b"PK") && file.windows(part.len()).any(|w| w == part.as_bytes())
}

#[tokio::test]
async fn a_sheet_a_document_and_a_deck_each_count_once_and_only_for_themselves() {
    let owner = Owner::new();

    let sheet = owner
        .call(
            "office_create",
            json!({"kind": "sheet", "title": "Site costs", "sheets": [{
                "name": "Costs",
                "columns": [{"name": "Item"}, {"name": "Cost", "type": "int"}],
                "rows": [["Cement", 30000]],
            }]}),
        )
        .await;
    let xlsx = owner.export(&sheet["note"], "xlsx").await;
    assert!(holds(&xlsx, "xl/workbook.xml"));
    assert_eq!(owner.used(), ["make-spreadsheet"]);

    let doc = owner
        .call(
            "office_create",
            json!({"kind": "doc", "title": "Supplier brief", "content": "## Terms\n\nPaid on delivery."}),
        )
        .await;
    assert!(holds(
        &owner.export(&doc["note"], "docx").await,
        "word/document.xml"
    ));
    let deck = owner
        .call(
            "office_create",
            json!({"kind": "slides", "title": "Fees plan", "content": "## Term one\n\n- Due in February"}),
        )
        .await;
    assert!(holds(
        &owner.export(&deck["note"], "pptx").await,
        "ppt/presentation.xml"
    ));

    // The next message: the sheet is now one the person already had.
    owner.work.clear();
    let read = owner
        .call(
            "office_edit",
            json!({"action": "blocks", "note": sheet["note"]}),
        )
        .await;
    let table = read["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["src"].as_str().unwrap().contains("Cement"))
        .unwrap();
    owner
        .call(
            "office_edit",
            json!({"action": "add_rows", "note": sheet["note"], "block": table["index"],
                   "hash": table["hash"], "rows": [["Sand", 12000]]}),
        )
        .await;
    let csv = String::from_utf8(owner.export(&sheet["note"], "csv").await).unwrap();
    assert!(csv.contains("Cement") && csv.contains("Sand"), "{csv}");

    let mut used = owner.used();
    used.sort();
    assert_eq!(
        used,
        [
            "build-deck",
            "edit-document",
            "make-spreadsheet",
            "write-document"
        ]
    );
}
