use super::*;
use crate::talk_api::tests::{begin, hand, messages, say, state};
use hq_talk::session::Who;

fn corner() -> Plan {
    Plan {
        about: "Reading corner".into(),
        goal: "Somewhere quiet to read.".into(),
        decided: vec!["Two shelves.".into()],
        steps: vec!["Measure the room.".into(), "Buy the wood.".into()],
        open: vec!["Who paints it?".into()],
    }
}

fn read(state: &WsState, path: &str) -> String {
    std::fs::read_to_string(state.vault_path.join(path)).unwrap()
}

fn talk(state: &WsState, id: &str) -> Talk {
    state
        .db
        .with_conn(|c| talks::get(c, id))
        .unwrap()
        .expect("a talk")
}

fn finish(state: &WsState, id: &str) -> String {
    super::super::end(state, id, &Summary::default())
        .unwrap()
        .expect("a card")
}

/// A talk that ended with `plan`, and the note it left.
async fn planned(state: &Arc<WsState>, plan: &Plan) -> String {
    let id = begin(state).await;
    say(state, &id, 1, Who::Owner, "Let's plan it.").await;
    keep_plan(state, &id, plan).unwrap();
    finish(state, &id);
    talk(state, &id).plan_note.expect("a note")
}

#[tokio::test]
async fn a_talk_with_a_plan_leaves_a_note_and_a_card_that_names_it() {
    let (state, main) = state();
    let note = planned(&state, &corner()).await;
    assert!(note.starts_with("Notebooks/Plans/Reading corner 20") && note.ends_with(".md"));
    let raw = read(&state, &note);
    assert!(raw.contains("type: plan") && raw.contains("1. Measure the room.\n2. Buy the wood."));
    let card = messages(&state, &main).pop().unwrap();
    let text = &card.message.content;
    assert!(
        text.starts_with("**We planned for a minute: Reading corner.**"),
        "{text}"
    );
    assert!(text.contains("Steps\n\n- Measure the room.") && text.contains(&format!("`{note}`")));
    assert_eq!(card.meta.unwrap()["talk"]["plan"], json!(note));
}

#[tokio::test]
async fn work_gets_the_plan_and_the_note_goes_on_changing_with_the_talk() {
    let (state, _) = state();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Okay, build it.").await;
    keep_plan(&state, &id, &corner()).unwrap();
    assert_eq!(hand(&state, &id, 1).await["words"], "Okay, build it.");
    let note = talk(&state, &id).plan_note.expect("written for the work");
    let part = for_work(&state, &talk(&state, &id)).unwrap();
    assert_eq!(part.note.as_deref(), Some(note.as_str()));
    assert!(!part.outside);
    let sent = crate::ws::with_talk(
        &crate::ws::TalkPart {
            id: id.clone(),
            before: String::new(),
            plan: Some(part),
        },
        "Okay, build it.",
    );
    assert!(sent.starts_with("Okay, build it."));
    assert!(sent.contains("STEP: Buy the wood.") && sent.contains(&note));

    // A link id in its head is no work on the plan.
    let raw = read(&state, &note).replacen("type: plan", "type: plan\npinned: true", 1);
    std::fs::write(state.vault_path.join(&note), raw).unwrap();
    let mut more = corner();
    more.open.clear();
    more.decided.push("Ruth paints it.".into());
    keep_plan(&state, &id, &more).unwrap();
    finish(&state, &id);
    assert_eq!(talk(&state, &id).plan_note.as_deref(), Some(note.as_str()));
    let raw = read(&state, &note);
    assert!(raw.contains("- Ruth paints it.") && raw.contains("pinned: true"));
    assert!(!raw.contains("Still open"));
}

#[tokio::test]
async fn an_earlier_plan_is_found_by_its_words_or_is_the_latest() {
    let (state, _) = state();
    let first = planned(&state, &corner()).await;
    let shed = Plan {
        about: "Garden shed".into(),
        ..corner()
    };
    planned(&state, &shed).await;
    let id = begin(&state).await;
    let ask = |words| earlier_plan(&state, &id, words, None).unwrap();
    assert_eq!(ask("Let's carry on with the plan"), Some(shed));
    assert_eq!(
        ask("Go back to the plan for the reading corner"),
        Some(corner())
    );
    assert_eq!(talk(&state, &id).plan_note, Some(first));
}

#[tokio::test]
async fn a_note_the_owner_worked_on_is_read_as_it_is_and_not_written_over() {
    let (state, _) = state();
    let note = planned(&state, &corner()).await;
    let theirs = read(&state, &note).replace("Two shelves.", "Three shelves.")
        + "\n## Prices\n\nWood is dear.\n";
    std::fs::write(state.vault_path.join(&note), &theirs).unwrap();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Carry on with the plan.").await;
    let plan = earlier_plan(&state, &id, "Carry on with the plan", None)
        .unwrap()
        .unwrap();
    assert_eq!(plan.decided, ["Three shelves."]);
    finish(&state, &id);
    assert_eq!(read(&state, &note), theirs);
    let new = talk(&state, &id).plan_note.unwrap();
    assert_ne!(new, note);
    assert!(read(&state, &new).contains("Three shelves."));
}

#[tokio::test]
async fn a_plan_with_something_from_outside_says_so_wherever_it_goes() {
    let (state, _) = state();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Build it.").await;
    state.db.with_conn(|c| talks::read_outside(c, &id)).unwrap();
    keep_plan(&state, &id, &corner()).unwrap();
    let part = for_work(&state, &talk(&state, &id)).unwrap();
    assert!(part.outside, "the turn starts tainted");
    let note = part.note.unwrap();
    let raw = read(&state, &note);
    let internal = state
        .db
        .with_conn(|c| provenance::only_internal_sources(c, &note, &raw))
        .unwrap();
    assert!(!internal);
}

#[tokio::test]
async fn a_talk_that_is_over_or_notes_that_are_too_long_are_refused() {
    let (state, _) = state();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Hello.").await;
    let long = Plan {
        steps: vec!["x".repeat(5_000)],
        ..corner()
    };
    assert!(keep_plan(&state, &id, &long).is_err());
    finish(&state, &id);
    assert!(keep_plan(&state, &id, &corner()).is_err());
    assert_eq!(talk(&state, &id).plan_note, None);
}

#[test]
fn a_title_is_a_name_every_file_system_takes() {
    let called = |about: &str| {
        title(&Plan {
            about: about.into(),
            ..Plan::default()
        })
    };
    assert_eq!(called("../../etc: \"x\"?"), "etc x");
    assert_eq!(called("  "), "Plan");
}
