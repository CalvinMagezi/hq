//! Job card cases through the real governance stack: which chat a card belongs to, and the turn the
//! owner's answer starts (`parked::RESUME_MODE`).

use super::*;

fn owner_turn(db: &Arc<hq_db::Database>) -> ToolGuardian {
    isolate_config();
    let mut guardian =
        ToolGuardian::with_default_mode(vec![PathBuf::from("/tmp")], SecurityProfile::Standard);
    guardian.set_owner_approval(Some(OwnerApproval::new(db.clone(), CHAT_SCOPE)));
    guardian
}

fn new_db() -> Arc<hq_db::Database> {
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    driven_session(&db);
    db
}

const SCOPE_ARG: &str = hq_tools::harness_session::job_card::SCOPE_ARG;

/// Finding 1: the chat a card belongs to is the approval layer's scope, which lasts across turns.
/// A model that names another chat, or sends the key at all, is overwritten or stripped.
#[tokio::test]
async fn the_cards_chat_is_the_runtimes_scope_and_never_the_models() {
    let db = new_db();
    let turn = owner_turn(&db);
    for tool in ["job_card", "harness_session_spawn"] {
        let args = json!({ "action": "status", SCOPE_ARG: "web:somebody-else" });
        let (ran, _, seen) = call_seeing(&turn, tool, false, args).await;
        assert!(ran, "{tool}");
        assert_eq!(seen.unwrap()[SCOPE_ARG], CHAT_SCOPE, "{tool}");
    }
    // A tool that has nothing to do with cards is never given one.
    let (_, _, seen) = call_seeing(&turn, "task_list", true, json!({ SCOPE_ARG: "web:x" })).await;
    assert!(seen.unwrap().get(SCOPE_ARG).is_none());
    // A session with nobody to ask has no chat to name: the key the model sent is dropped.
    isolate_config();
    let terminal =
        ToolGuardian::with_default_mode(vec![PathBuf::from("/tmp")], SecurityProfile::Standard);
    let (_, _, seen) = call_seeing(
        &terminal,
        "job_card",
        false,
        json!({"action": "status", SCOPE_ARG: "web:t1"}),
    )
    .await;
    assert!(seen.unwrap().get(SCOPE_ARG).is_none());
}

/// A turn that parks `args`, then the owner approving the newest request.
async fn parked_and_approved(db: &Arc<hq_db::Database>, args: &Value) {
    let first = owner_turn(db);
    let (ran, text) = call(&first, "job_card", false, args.clone()).await;
    assert!(!ran && text.contains("parked"), "{text}");
    let id: String = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT id FROM value_items ORDER BY rowid DESC LIMIT 1",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(hq_db::value_items::approve_by_id(db, &id).unwrap());
}

fn resumed(db: &Arc<hq_db::Database>) -> ToolGuardian {
    let turn = owner_turn(db);
    turn.taint().set_resumed_by_answer();
    turn
}

/// An approval given after the turn's wait runs in a turn nobody typed. It runs exactly the
/// approved call when the chat read nothing from outside, and a tainted chat stays refused.
#[tokio::test]
async fn the_owners_answer_after_the_wait_runs_the_approved_card_once() {
    let db = new_db();
    let approved = job_card_start();
    parked_and_approved(&db, &approved).await;
    let turn = resumed(&db);
    let (ran, text) = call(&turn, "job_card", false, approved.clone()).await;
    assert!(ran, "the approved card runs: {text}");
    let (again, text) = call(&turn, "job_card", false, approved.clone()).await;
    assert!(!again && text.contains(ASKED_MARKER), "only once: {text}");
    let mut wider = approved;
    wider["max_helpers"] = json!(9);
    let (ran, text) = call(&turn, "job_card", false, wider).await;
    assert!(
        !ran && text.contains(ASKED_MARKER),
        "another card asks again: {text}"
    );
}

#[tokio::test]
async fn a_tainted_chat_asks_again_in_the_resumed_turn_and_a_watch_turn_is_refused_in_its_own_words()
 {
    let db = new_db();
    parked_and_approved(&db, &job_card_start()).await;
    let turn = resumed(&db);
    turn.taint().mark("web_fetch");
    let (ran, text) = call(&turn, "job_card", false, job_card_start()).await;
    assert!(!ran);
    assert!(text.contains("read outside text after"), "{text}");
    let watch = owner_turn(&db);
    watch.taint().set_unattended();
    let (ran, text) = call(&watch, "job_card", false, job_card_start()).await;
    assert!(!ran);
    assert_eq!(text, hq_core::job_card::NOT_TYPED_REFUSAL);
}
