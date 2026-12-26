use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hq_core::types::{ValueItem, ValueState};
use hq_db::value_items;
use serde_json::{Value, json};

use super::*;
use crate::governance::TaintTracker;
use crate::governance::owner_approval::OwnerApproval;

/// A sign-in page that shows one state per look, then keeps the last.
struct Scripted(Mutex<VecDeque<Seen>>);

#[async_trait]
impl SignInPages for Scripted {
    async fn look(&self, _args: &mut Value) -> Result<Seen, String> {
        let mut left = self.0.lock().unwrap();
        let next = if left.len() > 1 {
            left.pop_front()
        } else {
            left.front().cloned()
        };
        next.ok_or_else(|| "no page".to_string())
    }
}

fn page(state: PageSignIn) -> Seen {
    Seen::SignIn {
        site: "Microsoft",
        state,
    }
}

fn waiting(number: &str) -> Seen {
    page(PageSignIn::Waiting {
        number: Some(number.to_string()),
    })
}

fn tool(pages: Vec<Seen>) -> (SignInWaitTool, Arc<Database>) {
    let db = Arc::new(Database::open_memory().unwrap());
    let approval = OwnerApproval::new(db.clone(), "web:t1");
    let asks = AskOwnerTool::new(approval, TaintTracker::new());
    let timing = Timing {
        poll: Duration::from_millis(5),
        appear: Duration::from_millis(60),
        answer: Duration::from_millis(600),
    };
    let tool =
        SignInWaitTool::with_pages(asks, Box::new(Scripted(Mutex::new(pages.into()))), timing);
    (tool, db)
}

fn args() -> Value {
    json!({"why": "Azure login to deploy the API."})
}

fn cards(db: &Database) -> Vec<ValueItem> {
    value_items::list_by_state(db, ValueState::Pending).unwrap()
}

fn number_on(db: &Database, card: &ValueItem) -> Option<String> {
    let ask = hq_db::owner_asks::get_by_item(db, &card.id)
        .unwrap()
        .unwrap();
    let questions: Vec<hq_core::ask::AskQuestion> =
        serde_json::from_str(&ask.questions_json).unwrap();
    questions[0].sign_in.as_ref().and_then(|s| s.number.clone())
}

/// The first card that shows up while `call` runs.
async fn first_card(db: &Database) -> ValueItem {
    for _ in 0..200 {
        if let Some(card) = cards(db).into_iter().next() {
            return card;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    panic!("no card was raised");
}

fn pick(db: &Database, card: &ValueItem, option: &str) {
    let ask = hq_db::owner_asks::get_by_item(db, &card.id)
        .unwrap()
        .unwrap();
    let questions: Vec<hq_core::ask::AskQuestion> =
        serde_json::from_str(&ask.questions_json).unwrap();
    let answers = json!({ questions[0].id.clone(): {"options": [option]} });
    let valid = hq_core::ask::validate_answers(&questions, &answers).unwrap();
    hq_db::owner_asks::record_answers(
        db,
        &ask.id,
        &serde_json::to_string(&valid).unwrap(),
        chrono::Utc::now().timestamp(),
    )
    .unwrap();
    value_items::answer_by_id(db, &card.id, "approved").unwrap();
    crate::governance::owner_approval::ring_answer_bell();
}

#[tokio::test]
async fn the_number_shows_on_the_card_and_the_job_goes_on_when_the_page_moves() {
    let (tool, db) = tool(vec![
        waiting("42"),
        waiting("42"),
        waiting("42"),
        page(PageSignIn::Nothing),
    ]);
    let watch = db.clone();
    let seen = tokio::spawn(async move {
        let card = first_card(&watch).await;
        (number_on(&watch, &card), card)
    });
    let said = tool.call(&args()).await.unwrap();
    assert_eq!(said["status"], "moved_on", "{said}");
    let (number, card) = seen.await.unwrap();
    assert_eq!(number.as_deref(), Some("42"));
    // The number is on the card's own question and nowhere a push, a watch or the model reads.
    for words in [&card.title, &card.body, &said.to_string()] {
        assert!(!words.contains("42"), "{words}");
    }
    assert!(
        cards(&db).is_empty(),
        "the card goes once the page moves on"
    );
    let ask = hq_db::owner_asks::get_by_item(&db, &card.id)
        .unwrap()
        .unwrap();
    assert!(
        hq_db::parked_calls::get(&db, &ask.dedup_key)
            .unwrap()
            .is_none(),
        "no slot is left held"
    );
}

#[tokio::test]
async fn a_new_number_replaces_the_card() {
    let (tool, db) = tool(vec![
        waiting("42"),
        waiting("42"),
        waiting("77"),
        waiting("77"),
        waiting("77"),
        page(PageSignIn::Nothing),
    ]);
    let watch = db.clone();
    let seen = tokio::spawn(async move {
        let mut numbers = Vec::new();
        for _ in 0..600 {
            for card in cards(&watch) {
                let number = number_on(&watch, &card);
                if !numbers.contains(&number) {
                    numbers.push(number);
                }
            }
            assert!(
                cards(&watch).len() <= 1,
                "one number on the phone at a time"
            );
            if numbers.len() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        numbers
    });
    let said = tool.call(&args()).await.unwrap();
    assert_eq!(said["status"], "moved_on", "{said}");
    assert_eq!(
        seen.await.unwrap(),
        [Some("42".to_string()), Some("77".to_string())]
    );
}

#[tokio::test]
async fn a_request_that_ran_out_parks_a_retry_card_with_no_number() {
    let (tool, db) = tool(vec![waiting("42"), page(PageSignIn::Failed)]);
    let said = tool.call(&args()).await.unwrap();
    assert_eq!(said["status"], "parked", "{said}");
    let cards = cards(&db);
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].title, "Microsoft sign-in was not finished");
    assert_eq!(number_on(&db, &cards[0]), None);
    let ask = hq_db::owner_asks::get_by_item(&db, &cards[0].id)
        .unwrap()
        .unwrap();
    let parked = hq_db::parked_calls::get(&db, &ask.dedup_key)
        .unwrap()
        .unwrap();
    assert_eq!(parked.tool, crate::governance::ASK_OWNER_TOOL);
}

#[tokio::test]
async fn nothing_happening_in_time_parks_the_retry_card() {
    let (tool, db) = tool(vec![waiting("42")]);
    let said = tool.call(&args()).await.unwrap();
    assert_eq!(said["status"], "parked", "{said}");
    assert_eq!(cards(&db).len(), 1);
    assert_eq!(number_on(&db, &cards(&db)[0]), None);
}

#[tokio::test]
async fn the_owners_buttons_send_a_new_request_or_stop() {
    for (option, status) in [(SIGN_IN_AGAIN, "send_again"), (SIGN_IN_STOP, "stopped")] {
        let (tool, db) = tool(vec![waiting("42")]);
        let watch = db.clone();
        let tapping = tokio::spawn(async move {
            let card = first_card(&watch).await;
            pick(&watch, &card, option);
        });
        let said = tool.call(&args()).await.unwrap();
        tapping.await.unwrap();
        assert_eq!(said["status"], status, "{said}");
        assert!(cards(&db).is_empty());
    }
}

#[tokio::test]
async fn a_page_that_asks_for_nothing_raises_no_card() {
    let (tool, db) = tool(vec![page(PageSignIn::Nothing)]);
    let said = tool.call(&args()).await.unwrap();
    assert_eq!(said["status"], "no_prompt", "{said}");
    assert!(cards(&db).is_empty());
}

#[tokio::test]
async fn a_stopped_reply_takes_the_number_with_it() {
    let (tool, db) = tool(vec![waiting("42")]);
    let watch = db.clone();
    let call = tokio::spawn(async move { tool.call(&args()).await });
    first_card(&watch).await;
    call.abort();
    let _ = call.await;
    assert!(cards(&db).is_empty(), "no number stays on the phone");
}
