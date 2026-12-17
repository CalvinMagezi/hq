use super::*;

fn db() -> Arc<Database> {
    Arc::new(Database::open_memory().unwrap())
}

fn plan() -> Value {
    json!({
        "action": "create",
        "name": "Export to CSV",
        "slices": [
            {"title": "Write the exporter", "acceptance": ["rows match the sheet", "has tests"], "lane": "rust"},
            {"title": "Add the button", "acceptance": "button visible\nclick downloads a file", "waits_on": [1]},
            {"title": "Docs", "acceptance": ["the README names it"], "waits_on": [1, 2]}
        ]
    })
}

fn tool(db: &Arc<Database>) -> EpicPlanTool {
    EpicPlanTool { db: db.clone() }
}

#[tokio::test]
async fn a_plan_files_an_initiative_with_slices_acceptance_and_waits() {
    let db = db();
    let out = tool(&db).execute(plan()).await.unwrap();
    assert_eq!(out["slices"], 3);
    let table = out["table"].as_str().unwrap();
    assert!(
        table.contains("Write the exporter") && table.contains("waits on"),
        "{table}"
    );
    let id = out["initiative_id"].as_str().unwrap();
    let tasks = db.with_conn(|c| pr_tasks::epic_rows(c, id)).unwrap();
    assert_eq!(tasks.len(), 3);
    assert_eq!(tasks[2].waits_on.len(), 2);
    let first = db
        .with_conn(|c| t::get_task(c, &tasks[0].display_id))
        .unwrap()
        .unwrap();
    assert!(
        first
            .description
            .contains("Acceptance:\n- rows match the sheet\n- has tests")
    );
    assert!(
        first.tags.contains(&"lane:rust".to_string())
            && first.tags.contains(&"epic-slice".to_string())
    );
    assert_eq!(first.status, t::STATUS_TO_DO);
}

#[tokio::test]
async fn filing_the_same_plan_again_changes_nothing() {
    let db = db();
    tool(&db).execute(plan()).await.unwrap();
    let again = tool(&db).execute(plan()).await.unwrap();
    assert_eq!(again["slices"], 3);
    assert_eq!(again["filed_new"], false);
}

#[tokio::test]
async fn a_bad_plan_is_refused_before_anything_is_filed() {
    let db = db();
    let t = tool(&db);
    let mut none = plan();
    none["slices"][1]["acceptance"] = json!([]);
    assert!(
        t.execute(none)
            .await
            .unwrap_err()
            .to_string()
            .contains("acceptance")
    );
    let mut forward = plan();
    forward["slices"][0]["waits_on"] = json!([2]);
    assert!(
        t.execute(forward)
            .await
            .unwrap_err()
            .to_string()
            .contains("earlier slice")
    );
    let mut many = plan();
    many["slices"] = json!(
        (0..9)
            .map(|i| json!({"title": format!("s{i}"), "acceptance": ["x"]}))
            .collect::<Vec<_>>()
    );
    assert!(
        t.execute(many)
            .await
            .unwrap_err()
            .to_string()
            .contains("1 to 8")
    );
    assert!(t.execute(json!({"name": "x"})).await.is_err());
    let all = db
        .with_conn(|c| t::list_initiatives(c, None, None))
        .unwrap();
    assert!(all.iter().all(|i| i.name != "Export to CSV"));
}

#[tokio::test]
async fn a_tainted_chat_or_a_helper_may_not_file_a_plan() {
    let db = db();
    let t = tool(&db);
    let mut tainted = plan();
    tainted[crate::tasks::TAINTED_SESSION_ARG] = json!(true);
    assert!(
        t.execute(tainted)
            .await
            .unwrap_err()
            .to_string()
            .contains("outside text")
    );
    let mut helper = plan();
    helper[crate::harness_session::CALLER_SESSION_ARG] = json!("hs-1");
    assert!(
        t.execute(helper)
            .await
            .unwrap_err()
            .to_string()
            .contains("owner's own chat")
    );
}

#[tokio::test]
async fn show_reads_the_epic_back_with_progress() {
    let db = db();
    tool(&db).execute(plan()).await.unwrap();
    let out = tool(&db)
        .execute(json!({"action": "show", "name": "export-to-csv"}))
        .await
        .unwrap();
    assert_eq!(
        (out["open"].as_i64(), out["total"].as_i64()),
        (Some(3), Some(3))
    );
    assert!(
        tool(&db)
            .execute(json!({"action": "show", "name": "nope"}))
            .await
            .is_err()
    );
}
