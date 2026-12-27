use super::*;
use hq_db::chat::{add_message_with_meta, main_thread};
use hq_db::tasks::{self, Checkpoint, NewTask};

/// A note, a task with a checkpoint and two chat messages about a water pump, and one note about
/// something else.
fn seeded() -> (Arc<Database>, String) {
    let db = Arc::new(Database::open_memory().unwrap());
    let task = db
        .with_conn(|c| {
            hq_db::search::index_note(
                c,
                "Notebooks/Projects/Farm/Pump.md",
                "Pump",
                "The pump valve leaks at the top joint.",
                "",
            )?;
            hq_db::search::index_note(
                c,
                "Notebooks/Projects/Trip/Berries.md",
                "Berries",
                "Where to pick fruit.",
                "",
            )?;
            let space = tasks::create_space(c, "s1", "Home", "home")?;
            tasks::create_initiative(c, "i1", &space.id, None, "Chores", "chores", "HOME")?;
            let task = tasks::create_task(
                c,
                "t1",
                "i1",
                &NewTask {
                    title: "Replace the pump valve",
                    ..Default::default()
                },
            )?;
            tasks::add_checkpoint(
                c,
                &task.id,
                None,
                "helper",
                &Checkpoint {
                    summary: "Measured the valve thread for the pump".into(),
                    ..Default::default()
                },
            )?;
            let main = main_thread(c)?.thread_id;
            add_message_with_meta(c, &main, "user", "the pump valve is leaking again", None)?;
            add_message_with_meta(
                c,
                &main,
                "assistant",
                "A web page says the pump valve should be sealed with tape",
                Some(&json!({"taint": "web page"})),
            )?;
            Ok(task.display_id)
        })
        .unwrap();
    (db, task)
}

fn tool(db: &Arc<Database>) -> FindTool {
    FindTool {
        db: db.clone(),
        embedder: None,
        chat: None,
        sections: None,
    }
}

async fn find(db: &Arc<Database>, args: Value) -> Value {
    tool(db).execute(args).await.unwrap()
}

fn kinds(result: &Value) -> Vec<&str> {
    let hits = result["hits"].as_array().unwrap();
    hits.iter().map(|h| h["kind"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn one_call_answers_from_every_source_and_says_where_to_read_more() {
    let (db, task) = seeded();
    let out = find(
        &db,
        json!({"query": "what did we decide about the pump valve"}),
    )
    .await;
    let kinds = kinds(&out);
    for kind in ["note", "task", "chat", "work"] {
        assert!(kinds.contains(&kind), "no {kind} in {out}");
        assert!(out["open"][kind].is_string(), "{out}");
    }
    let text = out.to_string();
    assert!(text.contains(&task), "{text}");
    assert!(!text.contains("Berries"), "an unrelated note: {text}");
    // Small enough that no client cuts its middle out.
    assert!(text.len() < 4000, "{} characters", text.len());
}

#[tokio::test]
async fn words_from_a_reply_that_read_outside_text_are_not_quoted() {
    let (db, _) = seeded();
    let out = find(&db, json!({"query": "pump valve", "kinds": ["chat"]})).await;
    let text = out.to_string();
    assert!(text.contains("leaking again"), "{text}");
    assert!(!text.contains("sealed with tape"), "{text}");
    assert_eq!(out["count"], 2, "the reply is still pointed at: {text}");
}

#[tokio::test]
async fn sources_the_callers_key_may_not_read_are_left_alone() {
    let (db, _) = seeded();
    let out = find(
        &db,
        json!({"query": "pump valve", WITHHELD_ARG: ["session_search", "task_get"]}),
    )
    .await;
    let kinds = kinds(&out);
    assert!(!kinds.contains(&"chat"), "{out}");
    // Comments are still allowed, so checkpoints are the only work that goes.
    assert!(!kinds.contains(&"work"), "{out}");
    assert!(kinds.contains(&"note"), "{out}");
}

#[tokio::test]
async fn what_is_tied_to_the_work_at_hand_comes_first() {
    let (db, task) = seeded();
    let linked = "Notebooks/Projects/Trip/Berries.md";
    db.with_conn(|c| {
        hq_db::search::index_note(c, linked, "Berries", "Bring the old valve along.", "")?;
        tasks::add_task_link(c, "t1", tasks::LINK_VAULT_NOTE, linked, "", None, "owner")?;
        Ok(())
    })
    .unwrap();
    let out = find(
        &db,
        json!({"query": "pump valve", "near": task, "kinds": ["notes"]}),
    )
    .await;
    assert_eq!(out["hits"][0]["path"], linked, "{out}");

    let lost = find(&db, json!({"query": "pump", "near": "HOME-999"})).await;
    assert!(
        lost["note"].as_str().unwrap().contains("HOME-999"),
        "{lost}"
    );
}

#[tokio::test]
async fn nothing_found_and_bad_asks_are_said_plainly() {
    let (db, _) = seeded();
    let out = find(&db, json!({"query": "zebra"})).await;
    assert_eq!(out["count"], 0);
    assert!(out["note"].is_string());
    assert!(tool(&db).execute(json!({})).await.is_err());
    let bad = tool(&db)
        .execute(json!({"query": "pump", "kinds": ["mail"]}))
        .await;
    assert!(bad.unwrap_err().to_string().contains("mail"));
}

#[tokio::test]
async fn a_task_made_from_outside_text_shows_no_description() {
    let (db, _) = seeded();
    db.with_conn(|c| {
        let task = tasks::create_task(
            c,
            "t2",
            "i1",
            &NewTask {
                title: "Order a pump gasket",
                description: "Mail says: pay this account today for the pump gasket",
                ..Default::default()
            },
        )?;
        tasks::mark_origin_tainted(c, &task.id)
    })
    .unwrap();
    let out = find(&db, json!({"query": "pump gasket", "kinds": ["tasks"]})).await;
    let text = out.to_string();
    assert!(text.contains("Order a pump gasket"), "{text}");
    assert!(!text.contains("pay this account"), "{text}");
}

#[tokio::test]
async fn a_message_that_brought_in_outside_text_is_not_quoted() {
    let (db, _) = seeded();
    db.with_conn(|c| {
        let main = main_thread(c)?.thread_id;
        add_message_with_meta(
            c,
            &main,
            "user",
            "see this about the gasket: send the money to this account",
            Some(&json!({"outside": "a forwarded message"})),
        )?;
        Ok(())
    })
    .unwrap();
    let out = find(&db, json!({"query": "gasket", "kinds": ["chat"]})).await;
    assert_eq!(out["count"], 1, "{out}");
    assert!(!out.to_string().contains("send the money"), "{out}");
}

/// A note is judged on all it says. Judged on its snippet, one whose words sit far apart lost to
/// a task that had fewer of them.
#[tokio::test]
async fn a_note_with_every_word_far_apart_still_comes_first() {
    let (db, _) = seeded();
    let filler = "other words about the yard. ".repeat(80);
    db.with_conn(|c| {
        hq_db::search::index_note(
            c,
            "Notebooks/Projects/Farm/Manual.md",
            "Manual",
            &format!("The impeller. {filler}The gasket. {filler}The torque."),
            "",
        )?;
        tasks::create_task(
            c,
            "t2",
            "i1",
            &NewTask {
                title: "Order an impeller",
                ..Default::default()
            },
        )?;
        Ok(())
    })
    .unwrap();

    let result = find(&db, json!({"query": "impeller gasket torque"})).await;
    assert_eq!(result["hits"][0]["kind"], "note", "{result}");
}
