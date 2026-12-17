//! `report_review`: how a review helper hands back its verdict (docs/TASK_VERIFICATION.md,
//! "Reviews by a helper").
//!
//! The verdict is stored against the session the gateway attested for the call, never one the
//! caller names, and only for a session started for review. It lands once. The pass that started
//! the helper reads it back by that session's id and parses it as strictly as any reviewer's
//! answer, so a helper that writes something else has not reviewed.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use hq_db::harness_sessions_registry::{
    self as registry,
    settle::{self, MAX_REVIEW_VERDICT_BYTES, store_review_verdict},
};
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};
use std::sync::Arc;

/// The keys of a verdict. Anything else the caller sent, `session_id` included, is dropped.
const KEYS: [&str; 3] = ["criteria", "flags_addressed", "summary"];

pub struct ReportReviewTool {
    pub(super) db: Arc<Database>,
}

/// The verdict as stored: only its own keys, as JSON text.
fn verdict_text(args: &Value) -> Result<String> {
    let mut kept = serde_json::Map::new();
    for key in KEYS {
        if let Some(v) = args.get(key) {
            kept.insert(key.to_string(), v.clone());
        }
    }
    if !kept.get("criteria").is_some_and(Value::is_array) {
        bail!("criteria is required: one entry for every criterion you were asked to judge");
    }
    let text = serde_json::to_string(&Value::Object(kept))?;
    if text.len() > MAX_REVIEW_VERDICT_BYTES {
        bail!("the verdict is too long: shorten the notes");
    }
    Ok(text)
}

#[async_trait]
impl HqTool for ReportReviewTool {
    fn name(&self) -> &str {
        "report_review"
    }

    fn description(&self) -> &str {
        "Give your verdict as a reviewer, once, as your last step. Only a session HQ started to review a task may call it. Answer every criterion you were given, copying its text exactly, with result pass, fail or unclear and the ids of the observations that show it. Then end your turn."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "criteria": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "text": { "type": "string" },
                            "result": { "type": "string", "enum": ["pass", "fail", "unclear"] },
                            "observation_ids": { "type": "array", "items": { "type": "string" } },
                            "note": { "type": "string" }
                        },
                        "required": ["text", "result"]
                    }
                },
                "flags_addressed": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "kind": { "type": "string" },
                            "justified": { "type": "boolean" },
                            "note": { "type": "string" }
                        },
                        "required": ["kind", "justified"]
                    }
                },
                "summary": { "type": "string", "description": "One or two sentences on whether the work is done." }
            },
            "required": ["criteria"]
        })
    }

    fn category(&self) -> &str {
        "harness"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let Some(session) = super::caller_session(&args).map(str::to_string) else {
            bail!("only a session HQ launched can report a review");
        };
        let text = verdict_text(&args)?;
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || -> Result<Value> {
            let row = db.with_conn(|c| registry::get(c, &session))?;
            if row.is_none_or(|r| r.purpose != super::Purpose::Review.as_str()) {
                bail!("this session was not started to review a task");
            }
            if !db.with_conn(|c| store_review_verdict(c, &session, &text))? {
                bail!("a verdict was already recorded for this session");
            }
            // Only a watched helper has a driver to wake; one a task review polls has none.
            db.with_conn(|c| registry::set_wake(c, &session, settle::WAKE_REVIEW_REPORTED))?;
            Ok(json!({
                "recorded": "review",
                "next": "HQ has your verdict. End your turn now; do not start new work.",
            }))
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::harness_sessions_registry::{NewSession, Placement, settle::review_verdict_of};

    const GOOD: &str = r#"[{"text":"it works","result":"pass","observation_ids":["o1"]}]"#;

    fn db_with(sessions: &[(&str, &str)]) -> Arc<Database> {
        let db = Arc::new(Database::open_memory().unwrap());
        db.with_conn(|c| {
            for (id, purpose) in sessions {
                registry::insert(
                    c,
                    &NewSession {
                        id,
                        harness: "claude-code",
                        label: "t",
                        cwd: "/t",
                        mission_id: None,
                        placement: Placement {
                            host: "native",
                            agent_name: id,
                            workspace_id: id,
                            pane_id: id,
                        },
                        purpose: Some(purpose),
                    },
                )?;
            }
            Ok(())
        })
        .unwrap();
        db
    }

    fn args(caller: Option<&str>, extra: Value) -> Value {
        let mut v =
            json!({ "criteria": serde_json::from_str::<Value>(GOOD).unwrap(), "summary": "done" });
        if let Some(c) = caller {
            v[super::super::origin::CALLER_SESSION_ARG] = json!(c);
        }
        if let Value::Object(extra) = extra {
            for (k, x) in extra {
                v[k] = x;
            }
        }
        v
    }

    fn stored(db: &Database, id: &str) -> Option<String> {
        db.with_conn(|c| review_verdict_of(c, id)).unwrap()
    }

    #[tokio::test]
    async fn the_verdict_is_filed_under_the_session_the_gateway_attested() {
        let db = db_with(&[("hs-a", "review"), ("hs-b", "review")]);
        let tool = ReportReviewTool { db: db.clone() };
        // The caller names another session; it is ignored.
        tool.execute(args(Some("hs-a"), json!({ "session_id": "hs-b" })))
            .await
            .unwrap();
        assert!(stored(&db, "hs-a").unwrap().contains("it works"));
        assert_eq!(stored(&db, "hs-b"), None);
        assert!(!stored(&db, "hs-a").unwrap().contains("session_id"));
    }

    #[tokio::test]
    async fn a_call_without_an_attested_session_is_refused_even_if_it_names_one() {
        let db = db_with(&[("hs-a", "review")]);
        let tool = ReportReviewTool { db: db.clone() };
        let err = tool
            .execute(args(
                None,
                json!({ "session_id": "hs-a", "caller_session": "hs-a" }),
            ))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("HQ launched"), "{err}");
        assert_eq!(stored(&db, "hs-a"), None);
    }

    #[tokio::test]
    async fn only_a_session_started_to_review_may_report_and_only_once() {
        let db = db_with(&[("hs-code", "code"), ("hs-r", "review")]);
        let tool = ReportReviewTool { db: db.clone() };
        let err = tool
            .execute(args(Some("hs-code"), json!({})))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not started to review"), "{err}");
        assert_eq!(stored(&db, "hs-code"), None);
        tool.execute(args(Some("hs-r"), json!({}))).await.unwrap();
        let err = tool.execute(args(Some("hs-r"), json!({ "summary": "changed my mind" })));
        assert!(err.await.unwrap_err().to_string().contains("already"));
        assert!(stored(&db, "hs-r").unwrap().contains("done"));
    }

    #[tokio::test]
    async fn a_watched_reviewer_wakes_its_driver_and_an_unwatched_one_does_not() {
        let db = db_with(&[("hs-w", "review"), ("hs-u", "review")]);
        db.with_conn(|c| registry::set_owner(c, "hs-w", Some("thread-1")))
            .unwrap();
        let tool = ReportReviewTool { db: db.clone() };
        for id in ["hs-w", "hs-u"] {
            tool.execute(args(Some(id), json!({}))).await.unwrap();
        }
        let wake = |id: &str| {
            db.with_conn(|c| registry::get(c, id))
                .unwrap()
                .unwrap()
                .pm_wake
        };
        assert_eq!(wake("hs-w").as_deref(), Some(settle::WAKE_REVIEW_REPORTED));
        assert_eq!(wake("hs-u"), None);
    }

    #[test]
    fn a_verdict_needs_criteria_and_is_bounded() {
        assert!(verdict_text(&json!({ "summary": "ok" })).is_err());
        let long = "x".repeat(MAX_REVIEW_VERDICT_BYTES);
        assert!(verdict_text(&json!({ "criteria": [{ "note": long }] })).is_err());
    }
}
