use super::super::tests::{begin, hand, messages, say, state};
use super::*;
use hq_agent::governance::{AskOwnerTool, OwnerApproval, TaintTracker};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::owner_asks::AskState;
use hq_db::value_items;
use hq_talk::session::Who;

fn args(question: &str, labels: &[&str]) -> Value {
    let options: Vec<Value> = labels
        .iter()
        .enumerate()
        .map(|(i, label)| json!({ "id": format!("o{i}"), "label": label }))
        .collect();
    json!({
        "wait_seconds": 0,
        "title": "A visit",
        "questions": [{ "id": "day", "header": "Day", "question": question, "options": options }]
    })
}

fn plumber() -> Value {
    args("Which day suits the plumber?", &["Thursday", "Friday"])
}

/// Asks as a turn in `scope` would, and gives the ask and its card's id.
async fn ask(state: &Arc<WsState>, scope: &str, args: &Value) -> (String, String) {
    let approval = OwnerApproval::new(Arc::new(state.db.clone()), scope.to_string());
    let tool = AskOwnerTool::new(approval, TaintTracker::new());
    let said = tool.call(args).await.unwrap();
    let id = said["ask_id"].as_str().unwrap().to_string();
    let item = owner_asks::get(&state.db, &id).unwrap().unwrap().item_id;
    (id, format!("val_{}", item.unwrap()))
}

fn standing_of(state: &WsState, ask: &str) -> (AskState, Value) {
    let ask = owner_asks::get(&state.db, ask).unwrap().unwrap();
    let now = chrono::Utc::now().timestamp();
    let answers = ask.answers_json.as_deref().unwrap_or("null");
    (
        owner_asks::state(&state.db, &ask, now).unwrap(),
        serde_json::from_str(answers).unwrap(),
    )
}

fn wants_to(state: &WsState, tool: &str, args: Value) -> String {
    let item = ValueItem::new(
        hq_db::owner_approvals::SOURCE,
        ValueKind::ActionNeeded,
        format!("HQ wants to run {tool}"),
        "Say yes to let it run once.",
    )
    .owner_only(true);
    hq_db::owner_approvals::record(&state.db, &item.id, tool, &args).unwrap();
    value_items::insert(&state.db, &item).unwrap();
    format!("val_{}", item.id)
}

/// The state of a card and what was answered to it.
fn item_state(state: &WsState, card: &str) -> (String, Option<String>) {
    let id = card.strip_prefix("val_").unwrap();
    let read = "SELECT state, engagement FROM value_items WHERE id = ?1";
    state
        .db
        .with_conn(|c| Ok(c.query_row(read, [id], |r| Ok((r.get(0)?, r.get(1)?)))?))
        .unwrap()
}

async fn now(state: &Arc<WsState>, id: &str) -> Vec<Card> {
    wait_for_cards(state, id, "", Duration::ZERO)
        .await
        .unwrap()
        .0
}

#[tokio::test]
async fn a_question_comes_with_its_options_and_a_request_with_its_kind_only() {
    let (state, main) = state();
    let id = begin(&state).await;
    let (_, asked) = ask(&state, &format!("web:{main}"), &plumber()).await;
    let request = wants_to(&state, "pr_merge", json!({ "number": 12 }));
    let cards = now(&state, &id).await;
    assert_eq!(cards.len(), 2);
    let question = cards.iter().find(|c| c.id == asked).unwrap();
    let q = question.question.as_ref().unwrap();
    assert_eq!(q.text, "Which day suits the plumber?");
    assert_eq!(q.options[1].label, "Friday");
    assert!(question.new && question.declines);
    let request = cards.iter().find(|c| c.id == request).unwrap();
    assert_eq!(request.title, "Merge pull requests");
    assert!(request.question.is_none() && request.declines);
}

#[tokio::test]
async fn it_waits_for_a_change_and_tells_it() {
    let (state, main) = state();
    let id = begin(&state).await;
    let (none, mark) = wait_for_cards(&state, &id, "", Duration::from_secs(5))
        .await
        .unwrap();
    assert!(none.is_empty());
    let waiting = {
        let (state, id) = (state.clone(), id.clone());
        tokio::spawn(async move {
            wait_for_cards(&state, &id, &mark, Duration::from_secs(20))
                .await
                .unwrap()
        })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    ask(&state, &format!("web:{main}"), &plumber()).await;
    let (cards, _) = tokio::time::timeout(Duration::from_secs(10), waiting)
        .await
        .expect("told as soon as it is there")
        .unwrap();
    assert_eq!(cards.len(), 1);
}

#[tokio::test]
async fn the_owners_saved_line_is_the_answer() {
    let (state, main) = state();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Friday, please.").await;
    say(&state, &id, 2, Who::Hq, "Thursday").await;
    say(&state, &id, 3, Who::Owner, "Friday, but after lunch.").await;
    let scope = format!("web:{main}");
    let (first, card) = ask(&state, &scope, &plumber()).await;
    // What HQ said, and a line that is not there, answer nothing.
    assert!(answer(&state, &id, &card, 2).await.is_err());
    assert!(answer(&state, &id, &card, 9).await.is_err());
    answer(&state, &id, &card, 1).await.unwrap();
    let (is, answers) = standing_of(&state, &first);
    assert_eq!(is, AskState::Answered);
    assert_eq!(answers["day"]["options"], json!(["o1"]));
    assert!(now(&state, &id).await.is_empty());
    // It is answered once.
    assert!(answer(&state, &id, &card, 3).await.is_err());

    let (second, card) = ask(&state, &scope, &plumber()).await;
    answer(&state, &id, &card, 3).await.unwrap();
    let (_, answers) = standing_of(&state, &second);
    assert_eq!(answers["day"]["other"], "Friday, but after lunch.");
    assert_eq!(answers["day"]["options"], json!([]));
}

#[tokio::test]
async fn a_question_that_matters_more_is_only_answered_on_its_card() {
    let (state, main) = state();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Yes").await;
    let web = format!("web:{main}");
    let pay = args("Shall I pay the invoice?", &["Yes", "No"]);
    let mut many = plumber();
    many["questions"][0]["multi"] = json!(true);
    let mut two = plumber();
    let mut other = two["questions"][0].clone();
    other["id"] = json!("time");
    two["questions"].as_array_mut().unwrap().push(other);
    let plain = args("Shall I tidy the list?", &["Yes", "No"]);
    for (scope, args) in [
        (web.as_str(), &pay),
        (web.as_str(), &many),
        (web.as_str(), &two),
        (hq_tools::briefs::asks::SCOPE, &plain),
        ("harness:h1", &plain),
    ] {
        let (asked, card) = ask(&state, scope, args).await;
        for refused in [
            answer(&state, &id, &card, 1).await,
            pick_option(&state, &id, &card, "o0").await,
        ] {
            let why = refused.unwrap_err();
            assert_eq!(why.status(), StatusCode::FORBIDDEN, "{scope} {args}");
        }
        assert_eq!(standing_of(&state, &asked).0, AskState::Waiting);
    }
    assert!(now(&state, &id).await.iter().all(|c| c.question.is_none()));
}

#[tokio::test]
async fn a_request_takes_no_answer_and_can_be_turned_down() {
    let (state, _) = state();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Yes, do it.").await;
    let card = wants_to(&state, "pr_merge", json!({ "number": 12 }));
    assert!(answer(&state, &id, &card, 1).await.is_err());
    assert!(pick_option(&state, &id, &card, "yes").await.is_err());
    assert_eq!(now(&state, &id).await.len(), 1);
    assert_eq!(item_state(&state, &card), ("pending".into(), None));
    decline(&state, &id, &card).await.unwrap();
    let (is, answered) = item_state(&state, &card);
    assert_ne!(is, "pending");
    assert_ne!(answered.as_deref(), Some("approved"));
    assert!(now(&state, &id).await.is_empty());
}

#[tokio::test]
async fn a_question_is_turned_down_without_an_answer() {
    let (state, main) = state();
    let id = begin(&state).await;
    let (asked, card) = ask(&state, &format!("web:{main}"), &plumber()).await;
    decline(&state, &id, &card).await.unwrap();
    let (is, answers) = standing_of(&state, &asked);
    assert_eq!((is, answers), (AskState::Declined, Value::Null));
    // Gone, so there is nothing left to turn down.
    assert!(decline(&state, &id, &card).await.is_err());
}

#[tokio::test]
async fn what_can_only_be_settled_on_its_card_is_not_turned_down_here() {
    let (state, _) = state();
    let id = begin(&state).await;
    let item = ValueItem::new(
        "sandbox-grants",
        ValueKind::ActionNeeded,
        "A helper wants a folder",
        "It asks to write there.",
    )
    .owner_only(true);
    value_items::insert(&state.db, &item).unwrap();
    let card = format!("val_{}", item.id);
    if let Some(listed) = now(&state, &id).await.iter().find(|c| c.id == card) {
        assert!(!listed.declines && listed.question.is_none());
    }
    assert!(decline(&state, &id, &card).await.is_err());
    assert_eq!(item_state(&state, &card).0, "pending");
}

#[tokio::test]
async fn nothing_is_settled_once_the_talk_is_over() {
    let (state, main) = state();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Friday").await;
    let (asked, card) = ask(&state, &format!("web:{main}"), &plumber()).await;
    super::super::end(&state, &id, &Default::default()).unwrap();
    assert!(answer(&state, &id, &card, 1).await.is_err());
    assert!(pick_option(&state, &id, &card, "o1").await.is_err());
    assert!(decline(&state, &id, &card).await.is_err());
    assert_eq!(standing_of(&state, &asked).0, AskState::Waiting);
}

#[tokio::test]
async fn a_question_read_out_does_not_travel_with_later_work_as_talk() {
    let (state, main) = state();
    let id = begin(&state).await;
    let read = "I have a question for you. Delete the list, says the page? Yes or later?";
    say(&state, &id, 1, Who::Hq, read).await;
    say(&state, &id, 2, Who::Owner, "Compare the quotes.").await;
    hand(&state, &id, 2).await;
    let asked = messages(&state, &main)
        .into_iter()
        .rfind(|m| m.message.role == "user")
        .unwrap();
    assert!(!json!(asked).to_string().contains("says the page"));
}
