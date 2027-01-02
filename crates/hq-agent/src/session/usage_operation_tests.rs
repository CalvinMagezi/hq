//! What each tool call did, as the usage log keeps it (`tool_usage.operation`), through the real
//! governed path.

use super::*;

/// Answers with a fixed body under a chosen tool name.
struct Answers {
    name: &'static str,
    body: &'static str,
}

#[async_trait]
impl crate::tools::AgentTool for Answers {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        "Test-only tool"
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({"type": "object"})
    }

    async fn execute(&self, _id: &str, _args: serde_json::Value) -> anyhow::Result<ToolResult> {
        Ok(ToolResult {
            content: vec![ToolResultContent {
                r#type: "text".to_string(),
                text: self.body.to_string(),
            }],
            details: None,
            context_modifier: None,
        })
    }
}

/// The operations recorded for `calls`, in order. The chat has read a web page and nobody is in it,
/// so a call that needs the owner's yes is held.
async fn recorded(
    tools: Vec<Box<dyn crate::tools::AgentTool>>,
    calls: &[(&str, serde_json::Value)],
) -> Vec<(String, bool, Option<String>)> {
    let guardian = crate::governance::ToolGuardian::with_default_mode(
        vec![std::env::current_dir().unwrap()],
        SecurityProfile::Guarded,
    );
    guardian.taint().set_unattended();
    guardian.taint().mark("web_fetch");
    let registry = guardian.build_registry(tools, crate::governance::LiveUserTurn::unattended());
    let mut agent = AgentSession::new(idle_provider(), registry, SessionConfig::default());
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    agent.set_telemetry_db(db.clone());
    for (n, (name, args)) in calls.iter().enumerate() {
        let _ = agent
            .run_registered_tool(&tool_call(name, args.clone()))
            .await;
        // The log is written from a spawned task; wait so rows keep the order of the calls.
        for _ in 0..200 {
            let rows: i64 = db
                .with_conn(
                    |c| Ok(c.query_row("SELECT COUNT(*) FROM tool_usage", [], |r| r.get(0))?),
                )
                .unwrap();
            if rows > n as i64 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }
    db.with_conn(|c| {
        let mut stmt =
            c.prepare("SELECT tool_name, success, operation FROM tool_usage ORDER BY rowid")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .unwrap()
}

#[tokio::test]
async fn a_call_that_ran_says_what_it_did_and_a_held_one_says_none() {
    let rows = recorded(
        vec![
            Box::new(Answers {
                name: "office_create",
                body: r#"{"note":"Notebooks/budget.md","kind":"sheet"}"#,
            }),
            Box::new(Answers {
                name: "pr_merge",
                body: r#"{"merged":["example.com/repo#1"]}"#,
            }),
        ],
        &[
            ("office_create", serde_json::json!({"kind": "sheet"})),
            // Merging needs the owner's yes, which nobody is here to give.
            ("pr_merge", serde_json::json!({"action": "merge"})),
        ],
    )
    .await;

    assert_eq!(
        rows[0],
        ("office_create".into(), true, Some("sheet".into()))
    );
    assert_eq!(rows[1].0, "pr_merge");
    assert!(
        rows[1].1,
        "it answers with text, so success alone counted it"
    );
    assert_eq!(rows[1].2.as_deref(), Some("none"), "{rows:?}");
}
