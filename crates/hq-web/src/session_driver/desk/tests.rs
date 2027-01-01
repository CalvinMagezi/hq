use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use hq_db::helper_desk::{self as notes, Step};
use hq_db::owner_asks;
use hq_tools::goals::crew::Planner;
use hq_tools::harness_session::answer::{Answerer, Choice};

use super::*;

fn temp_db() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("hq-helper-desk-{}.db", uuid::Uuid::new_v4()))
}

struct Fake {
    prompt: Prompt,
    answered: Mutex<Vec<(u64, Choice)>>,
    said: Mutex<Vec<String>>,
}

impl Pane for Fake {
    fn prompt(&self, _: &str) -> Result<Prompt> {
        Ok(self.prompt.clone())
    }

    fn answer(&self, _: &str, seq: u64, choice: Choice, who: Answerer) -> Result<()> {
        assert!(matches!(who, Answerer::Automated(_)), "{who:?}");
        self.answered.lock().unwrap().push((seq, choice));
        Ok(())
    }

    fn say(&self, _: &str, text: &str, who: Answerer) -> Result<()> {
        assert!(matches!(who, Answerer::Automated(_)), "{who:?}");
        self.said.lock().unwrap().push(text.to_string());
        Ok(())
    }
}

struct Says(&'static str);

#[async_trait]
impl Planner for Says {
    async fn ask(&self, _: &str, _: &str) -> Result<String> {
        Ok(self.0.to_string())
    }
}

fn option(id: u32, label: &str, remember: bool) -> hq_tools::agent_host::PendingOption {
    serde_json::from_value(serde_json::json!({
        "id": id, "label": label, "remember": remember, "typed": false, "selected": id == 1
    }))
    .unwrap()
}

fn command(command: &str) -> Prompt {
    Prompt {
        dialog: Some(Dialog {
            seq: 7,
            kind: "command".into(),
            question: Some("Would you like to run the following command?".into()),
            command: Some(command.into()),
            options: vec![
                option(1, "Yes, proceed", false),
                option(2, "Yes, and don't ask again", true),
                option(3, "No", false),
            ],
            truncated: false,
        }),
        screen: Vec::new(),
    }
}

fn pane(prompt: Prompt) -> Arc<Fake> {
    Arc::new(Fake {
        prompt,
        answered: Mutex::new(Vec::new()),
        said: Mutex::new(Vec::new()),
    })
}

/// A helper that has been blocked for `minutes`, watched by `thread`.
fn blocked(minutes: i64, thread: Option<&str>) -> Arc<Database> {
    let db = Arc::new(Database::open(&temp_db()).unwrap());
    block_in(&db, minutes, thread);
    db
}

fn block_in(db: &Database, minutes: i64, thread: Option<&str>) {
    db.with_conn(|c| {
        registry::insert(
            c,
            &registry::NewSession {
                id: "hs-a",
                harness: "codex",
                label: "goal-1 the step",
                cwd: "/w",
                mission_id: None,
                placement: registry::Placement {
                    host: "laptop",
                    agent_name: "hs-a",
                    workspace_id: "w1",
                    pane_id: "w1:p1",
                },
                purpose: None,
            },
        )?;
        if let Some(thread) = thread {
            registry::set_owner(c, "hs-a", Some(thread))?;
        }
        registry::set_seen(c, "hs-a", "blocked")?;
        registry::record_event(c, "hs-a", "blocked", "supervisor", None)?;
        c.execute(
            "UPDATE harness_session_events SET created_at = datetime('now', ?1)",
            [format!("-{minutes} minutes")],
        )?;
        Ok(())
    })
    .unwrap();
}

fn step(db: &Database) -> Option<Step> {
    db.with_conn(|c| {
        let block = notes::latest_block(c, "hs-a")?.unwrap();
        Ok(notes::note(c, "hs-a", block)?.map(|n| n.step))
    })
    .unwrap()
}

fn cards(db: &Database) -> Vec<owner_asks::Ask> {
    db.with_conn(|c| owner_asks::waiting(c, chrono::Utc::now().timestamp()))
        .unwrap()
        .into_iter()
        .map(|w| w.ask)
        .collect()
}

async fn run(db: &Arc<Database>, pane: &Arc<Fake>, says: &'static str) {
    pass(db, pane.clone(), Some(&Says(says))).await;
}

#[tokio::test]
async fn a_step_inside_the_task_is_approved_without_the_owner() {
    let db = blocked(2, None);
    let pane = pane(command("cargo test"));
    run(&db, &pane, r#"{"do":"approve","option":1}"#).await;
    assert_eq!(*pane.answered.lock().unwrap(), vec![(7, Choice::Option(1))]);
    assert_eq!(step(&db), Some(Step::Answered));
    assert!(cards(&db).is_empty());
}

#[tokio::test]
async fn what_only_the_owner_may_allow_becomes_a_card_and_is_not_answered() {
    for (command_line, says) in [
        ("cargo test", r#"{"do":"approve","option":2}"#),
        ("rm -rf data", r#"{"do":"approve","option":1}"#),
        ("sudo make install", r#"{"do":"approve","option":1}"#),
        ("cargo test", "not json"),
    ] {
        let db = blocked(2, None);
        let pane = pane(command(command_line));
        run(&db, &pane, says).await;
        assert!(pane.answered.lock().unwrap().is_empty(), "{command_line}");
        assert_eq!(step(&db), Some(Step::Asked), "{command_line}");
        let card = &cards(&db)[0];
        assert!(card.context.contains(command_line), "{}", card.context);
        assert!(
            card.questions_json.contains("d1"),
            "{}",
            card.questions_json
        );
    }
}

/// Codex asking before a tool of another MCP server: the model says yes, the owner is asked.
#[tokio::test]
async fn a_yes_to_an_outside_tool_is_the_owners_to_give() {
    let db = blocked(2, None);
    let pane = pane(Prompt {
        dialog: Some(Dialog {
            seq: 7,
            kind: "question".into(),
            question: Some("Allow the sample MCP server to run tool \"hq_call\"?".into()),
            command: Some("tool: vault_search".into()),
            options: vec![
                option(1, "Allow", false),
                option(2, "Allow for this session", true),
                option(3, "Always allow", true),
                option(4, "Cancel", false),
            ],
            truncated: false,
        }),
        screen: Vec::new(),
    });
    run(&db, &pane, r#"{"do":"approve","option":1}"#).await;
    assert!(pane.answered.lock().unwrap().is_empty());
    assert_eq!(step(&db), Some(Step::Asked));
    let card = &cards(&db)[0];
    assert!(
        card.questions_json.contains("d1"),
        "{}",
        card.questions_json
    );
}

#[tokio::test]
async fn a_screen_with_no_question_is_looked_at_again_before_the_owner_hears() {
    let db = blocked(2, None);
    let pane = pane(Prompt {
        dialog: None,
        screen: vec!["Would you like to know more? yes, it is working".into()],
    });
    run(&db, &pane, r#"{"do":"wait"}"#).await;
    assert_eq!(step(&db), Some(Step::Waiting));
    assert!(cards(&db).is_empty());
    assert!(
        db.with_conn(|c| notes::holds(c, "hs-a", chrono::Utc::now().timestamp()))
            .unwrap()
    );
    // Too soon to look again.
    run(&db, &pane, r#"{"do":"ask"}"#).await;
    assert!(cards(&db).is_empty());
}

#[tokio::test]
async fn a_fresh_block_is_left_alone() {
    let db = blocked(0, None);
    let pane = pane(command("cargo test"));
    run(&db, &pane, r#"{"do":"approve","option":1}"#).await;
    assert!(pane.answered.lock().unwrap().is_empty());
    assert_eq!(step(&db), None);
}

#[tokio::test]
async fn a_driving_chat_goes_first_and_the_card_follows_if_it_is_still_stuck() {
    let early = blocked(2, Some("thread-1"));
    let first = pane(command("cargo test"));
    run(&early, &first, r#"{"do":"approve","option":1}"#).await;
    assert_eq!(step(&early), None);

    let late = blocked(12, Some("thread-1"));
    let second = pane(command("cargo test"));
    run(&late, &second, r#"{"do":"approve","option":1}"#).await;
    assert!(second.answered.lock().unwrap().is_empty());
    assert_eq!(cards(&late).len(), 1);
    // Said once.
    run(&late, &second, r#"{"do":"approve","option":1}"#).await;
    assert_eq!(cards(&late).len(), 1);
}

#[tokio::test]
async fn an_unreadable_prompt_offers_the_models_answers_and_a_way_to_stop() {
    let db = blocked(2, None);
    let pane = pane(Prompt {
        dialog: None,
        screen: vec!["Which database should I use".into()],
    });
    let says = r#"{"do":"ask","question":"Which database?","options":["SQLite","Postgres"]}"#;
    run(&db, &pane, says).await;
    let card = &cards(&db)[0];
    assert!(card.context.contains("Which database should I use"));
    for wanted in ["Which database?", "SQLite", "Postgres", "Stop this helper"] {
        assert!(card.questions_json.contains(wanted), "{wanted}");
    }
}

#[tokio::test]
async fn without_a_model_the_owner_still_gets_a_card_they_can_answer() {
    let db = blocked(2, None);
    let pane = pane(command("cargo test"));
    pass(&db, pane.clone(), None).await;
    assert_eq!(cards(&db).len(), 1);
}

#[test]
fn a_command_too_long_to_show_is_never_offered_a_yes() {
    let prompt = command(&"x".repeat(SHOWN_CHARS + 1));
    let ids: Vec<String> = card_options(&prompt, &[])
        .into_iter()
        .map(|o| o.0)
        .collect();
    assert_eq!(ids, ["d3", "no", "stop"]);
}

#[test]
fn the_answer_is_read_out_of_the_words_around_it() {
    assert_eq!(
        parse("Sure:\n```json\n{\"do\":\"wait\"}\n```"),
        Some(Decision::Wait)
    );
    assert_eq!(parse("{\"do\":\"launch\"}"), None);
}

/// The owner's side of a helper's card, through the same routes the phone calls.
#[tokio::test]
async fn the_owner_can_put_off_and_answer_a_helpers_card() {
    static KEYS: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let keys = KEYS.get_or_init(|| tempfile::tempdir().unwrap());
    // SAFETY: set once to one value before any approval is signed.
    unsafe { std::env::set_var("HQ_CONFIG_PATH", keys.path().join("config.yaml")) };
    let vault = tempfile::tempdir().unwrap();
    let state = Arc::new(crate::WsState::new(vault.path().to_path_buf(), None));
    let db = Arc::new(state.db.clone());
    block_in(&db, 2, None);
    run(&db, &pane(command("sudo reboot")), "").await;
    let card = cards(&db).remove(0);

    let now = chrono::Utc::now().timestamp();
    assert_eq!(
        owner_asks::state(&db, &card, now).unwrap(),
        owner_asks::AskState::Waiting
    );
    let put_off = crate::ask_api::snooze_handler(
        axum::extract::State(state.clone()),
        axum::extract::Path(card.id.clone()),
        None,
    )
    .await;
    assert_eq!(put_off.status(), axum::http::StatusCode::OK);
    crate::ask_api::answer(
        &state,
        &card.id,
        &serde_json::json!({"a": {"options": ["no"]}}),
    )
    .await
    .unwrap();
    let card = owner_asks::get(&db, &card.id).unwrap().unwrap();
    assert_eq!(
        owner_asks::state(&db, &card, now).unwrap(),
        owner_asks::AskState::Answered
    );
}

/// Puts a card up for `prompt`, skips it through the phone's route and returns what came of it.
async fn skip(prompt: Prompt) -> (Arc<Database>, Arc<Fake>) {
    let vault = tempfile::tempdir().unwrap();
    let state = Arc::new(crate::WsState::new(vault.path().to_path_buf(), None));
    let db = Arc::new(state.db.clone());
    block_in(&db, 2, None);
    let helper = pane(prompt);
    run(&db, &helper, "").await;
    // Put up long enough ago that the desk is past its own wait after a look.
    db.with_conn(|c| {
        let block = notes::latest_block(c, "hs-a")?.unwrap();
        let at = chrono::Utc::now().timestamp() - 3600;
        notes::record(
            c,
            "hs-a",
            notes::Note {
                block,
                step: Step::Asked,
                tries: 1,
                at,
            },
        )
    })
    .unwrap();
    let card = cards(&db).remove(0);
    let item = card.item_id.clone().unwrap();

    let dismiss = serde_json::from_value(serde_json::json!({"action": "dismiss"})).unwrap();
    let done = crate::notifications_api::notification_action_handler(
        axum::extract::State(state.clone()),
        axum::extract::Path(format!("val_{item}")),
        axum::Json(dismiss),
    )
    .await;
    assert!(done.status().is_success(), "{}", done.status());
    assert!(cards(&db).is_empty());
    assert_eq!(
        owner_asks::state(&db, &card, chrono::Utc::now().timestamp()).unwrap(),
        owner_asks::AskState::Declined
    );
    (db, helper)
}

fn let_the_undo_pass(db: &Database) {
    db.with_conn(|c| {
        c.execute(
            "UPDATE value_items SET engaged_at = datetime('now', '-11 minutes')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn a_skipped_card_turns_the_dialog_down_once_the_undo_has_had_its_time() {
    let (db, helper) = skip(command("sudo reboot")).await;
    run(&db, &helper, "").await;
    assert!(
        helper.answered.lock().unwrap().is_empty(),
        "an Undo is still open"
    );

    let_the_undo_pass(&db);
    run(&db, &helper, "").await;
    run(&db, &helper, "").await;
    let told = Choice::Decline(Some(SKIPPED.to_string()));
    assert_eq!(*helper.answered.lock().unwrap(), vec![(7, told)]);
    assert_eq!(step(&db), Some(Step::Answered));
}

#[tokio::test]
async fn a_skipped_card_for_an_unread_prompt_is_said_in_words() {
    let (db, helper) = skip(Prompt::default()).await;
    let_the_undo_pass(&db);
    run(&db, &helper, "").await;
    assert_eq!(*helper.said.lock().unwrap(), vec![SKIPPED.to_string()]);
    assert!(helper.answered.lock().unwrap().is_empty());
}
