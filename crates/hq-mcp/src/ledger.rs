//! What the gateway writes to the agent ledger (`hq_db::ledger`) after each call.
//!
//! A call that changes something is always recorded, whether it worked or was refused. A call that
//! opens one task or one note is recorded as an open. A search is recorded as a hash of its query
//! and how many answers it gave. Every other read (lists, counts, status looks) is not, so the
//! ledger stays a record of what an agent touched, not of every look.

use hq_db::Connection;
use hq_db::actors::Origin;
use hq_db::ledger::{self, Entry, Kind, SubjectKind};
use serde_json::{Value, json};

/// The caller as the ledger needs it.
pub(crate) struct Who<'a> {
    pub actor: &'a str,
    pub origin: Option<&'a Origin>,
    /// The call's trace id (the caller's, or HQ's own), also handed to the tool as `_hq_trace_id`.
    pub trace_id: &'a str,
}

/// Task ids arrive under either key (`hq_tools::tasks::json::TASK_ID_KEYS`).
const TASK_KEYS: [&str; 2] = ["id", "task_id"];

fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// The one task or note a call is about, from what the caller passed, else from what came back
/// (a new task has no id until it is made). `None` when it names none, or several.
fn subject(tool: &str, args: &Value, result: Option<&Value>) -> Option<(SubjectKind, String)> {
    if tool.starts_with("task_") {
        let named = TASK_KEYS.iter().find_map(|k| text(args, k));
        let made = || {
            let from = |v: &Value| {
                v.get("display_id")
                    .or_else(|| v.get("id"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            };
            result.and_then(|r| from(r).or_else(|| r.get("task").and_then(from)))
        };
        return named
            .map(str::to_string)
            .or_else(made)
            .map(|id| (SubjectKind::Task, id));
    }
    if tool.starts_with("vault_") {
        // A folder or a glob is not a note: only a markdown path counts.
        let note = ["path", "from"]
            .iter()
            .find_map(|k| text(args, k))
            .filter(|p| p.ends_with(".md"));
        return note.map(|p| (SubjectKind::Note, p.to_string()));
    }
    None
}

/// How many answers a search gave: the length of the first list in the result.
fn result_count(result: &Value) -> Option<usize> {
    match result {
        Value::Array(a) => Some(a.len()),
        Value::Object(o) => o.values().find_map(|v| v.as_array().map(Vec::len)),
        _ => None,
    }
}

/// The few arguments the ledger reads (which task, which note, the search words, the batch), as
/// strings, plus every other argument's name with no value. Taken before the call runs so the
/// ledger never holds a note's content while the tool works on it.
pub(crate) fn digest(args: &Value) -> Value {
    const KEEP: [&str; 6] = ["id", "task_id", "path", "from", "query", "batch_id"];
    let mut out = serde_json::Map::new();
    if let Some(obj) = args.as_object() {
        for (key, value) in obj {
            let kept = KEEP
                .contains(&key.as_str())
                .then(|| value.as_str())
                .flatten()
                .map(|s| Value::String(s.chars().take(300).collect()));
            out.insert(key.clone(), kept.unwrap_or(Value::Null));
        }
    }
    Value::Object(out)
}

/// Record one call. `args` is what the caller sent (before the runtime's markers were added is
/// fine: `_hq_*` keys are left out). Best-effort: the caller drops the error.
pub(crate) fn record(
    conn: &Connection,
    who: &Who<'_>,
    tool: &str,
    read_only: bool,
    args: &Value,
    outcome: Result<&Value, &str>,
) -> anyhow::Result<()> {
    let result = outcome.ok();
    let subject = subject(tool, args, result);
    let (kind, extra) = if !read_only {
        (Kind::Write, None)
    } else if let Some(query) = text(args, "query") {
        let mut extra = json!({ "query_hash": ledger::query_hash(query) });
        if let Some(n) = result.and_then(result_count) {
            extra["results"] = json!(n);
        }
        (Kind::Search, Some(extra))
    } else if subject.is_some() {
        (Kind::Open, None)
    } else {
        return Ok(());
    };
    // A search is recorded as a hash, not as the subject a path argument might name.
    let subject = if kind == Kind::Search { None } else { subject };

    // The span is always this call's, with the caller's own span (when it sent a `traceparent`)
    // as its parent.
    let origin = who.origin;
    let span_id = ledger::new_span_id();
    let batch = args
        .get("batch_id")
        .and_then(Value::as_str)
        .filter(|b| !b.is_empty() && b.len() <= 64);
    ledger::append(
        conn,
        &Entry {
            kind,
            actor: who.actor,
            agent_session: origin.and_then(|o| o.agent_session.as_deref()),
            client: origin.and_then(|o| o.client.as_deref()),
            trace_id: who.trace_id,
            span_id: &span_id,
            parent_span_id: origin.and_then(|o| o.parent_span_id.as_deref()),
            batch_id: batch,
            tool: Some(tool),
            subject: subject.as_ref().map(|(k, id)| (*k, id.as_str())),
            ok: result.is_some(),
            detail: Some(ledger::call_detail(args, outcome.err(), extra)),
        },
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::Database;
    use hq_db::ledger::Query;

    fn rows(db: &Database) -> Vec<hq_db::ledger::Row> {
        db.with_conn(|c| Ok(ledger::query(c, &Query::default(), chrono::Utc::now())?.rows))
            .unwrap()
    }

    fn call(db: &Database, tool: &str, read_only: bool, args: Value, out: Result<Value, &str>) {
        db.with_conn(|c| {
            let who = Who {
                actor: "pr_codex-laptop",
                origin: None,
                trace_id: "0af7651916cd43dd8448eb211c80319c",
            };
            record(
                c,
                &who,
                tool,
                read_only,
                &args,
                out.as_ref().map_err(|e| *e),
            )
        })
        .unwrap();
    }

    #[test]
    fn the_digest_keeps_ids_and_drops_content() {
        let d = digest(&json!({"path": "a.md", "content": "long secret text", "_hq_actor": "x"}));
        assert_eq!(d["path"], "a.md");
        assert!(d["content"].is_null());
        assert!(!d.to_string().contains("secret"));
    }

    #[test]
    fn a_write_is_recorded_whether_it_worked_or_was_refused() {
        let db = Database::open_memory().unwrap();
        call(
            &db,
            "task_update",
            false,
            json!({"id": "WRK-4", "title": "secret title"}),
            Ok(json!({})),
        );
        call(
            &db,
            "vault_write_note",
            false,
            json!({"path": "Notebooks/a.md", "content": "x"}),
            Err("refused: system folder"),
        );
        let r = rows(&db);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].tool.as_deref(), Some("vault_write_note"));
        assert!(!r[0].ok);
        assert_eq!(r[0].subject_id.as_deref(), Some("Notebooks/a.md"));
        assert_eq!(
            r[0].detail.as_ref().unwrap()["error"],
            "refused: system folder"
        );
        assert_eq!(r[1].subject_kind.as_deref(), Some("task"));
        assert_eq!(r[1].subject_id.as_deref(), Some("WRK-4"));
        assert!(r[1].ok);
        assert!(!serde_json::to_string(&r).unwrap().contains("secret title"));
    }

    #[test]
    fn opening_one_task_or_note_is_recorded_but_listing_is_not() {
        let db = Database::open_memory().unwrap();
        call(&db, "task_get", true, json!({"id": "WRK-4"}), Ok(json!({})));
        call(
            &db,
            "vault_read",
            true,
            json!({"path": "Notebooks/a.md"}),
            Ok(json!({})),
        );
        call(
            &db,
            "vault_list",
            true,
            json!({"path": "Notebooks"}),
            Ok(json!({})),
        );
        call(&db, "task_overview", true, json!({}), Ok(json!({})));
        let r = rows(&db);
        assert_eq!(r.len(), 2);
        assert!(r.iter().all(|x| x.kind == "open"));
    }

    #[test]
    fn a_search_keeps_a_hash_and_a_count_never_the_words() {
        let db = Database::open_memory().unwrap();
        call(
            &db,
            "vault_search",
            true,
            json!({"query": "school fees plan"}),
            Ok(json!({"results": [1, 2, 3]})),
        );
        let r = rows(&db);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].kind, "search");
        let detail = r[0].detail.as_ref().unwrap();
        assert_eq!(detail["results"], 3);
        assert_eq!(detail["query_hash"], ledger::query_hash("school fees plan"));
        assert!(!serde_json::to_string(&r).unwrap().contains("school"));
    }

    #[test]
    fn a_new_task_is_named_by_what_came_back() {
        let db = Database::open_memory().unwrap();
        call(
            &db,
            "task_create",
            false,
            json!({"title": "x"}),
            Ok(json!({"task": {"display_id": "WRK-9", "id": "t1"}})),
        );
        assert_eq!(rows(&db)[0].subject_id.as_deref(), Some("WRK-9"));
    }

    #[test]
    fn the_callers_trace_and_client_are_kept_and_each_call_has_its_own_span() {
        let db = Database::open_memory().unwrap();
        let origin = Origin {
            agent_session: Some("as_abc".into()),
            client: Some("gemini-cli/0.9".into()),
            trace_id: Some("0af7651916cd43dd8448eb211c80319c".into()),
            parent_span_id: Some("b7ad6b7169203331".into()),
        };
        db.with_conn(|c| {
            let who = Who {
                actor: "grant:g1",
                origin: Some(&origin),
                trace_id: "0af7651916cd43dd8448eb211c80319c",
            };
            record(
                c,
                &who,
                "task_update",
                false,
                &json!({"id": "WRK-1"}),
                Ok(&json!({})),
            )?;
            record(
                c,
                &who,
                "task_update",
                false,
                &json!({"id": "WRK-1"}),
                Ok(&json!({})),
            )
        })
        .unwrap();
        let r = rows(&db);
        assert_eq!(r[0].trace_id, "0af7651916cd43dd8448eb211c80319c");
        assert_eq!(r[0].agent_session.as_deref(), Some("as_abc"));
        assert_eq!(r[0].client.as_deref(), Some("gemini-cli/0.9"));
        assert_eq!(r[0].parent_span_id.as_deref(), Some("b7ad6b7169203331"));
        assert_ne!(r[0].span_id, r[1].span_id);
    }
}
