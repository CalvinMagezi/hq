use super::*;

const NOTES: &str = "ABOUT: Reading corner\nGOAL: Somewhere quiet to read.\nDECIDED: Two shelves.\n\
                     STEP: Measure the room.\nOPEN: Who paints it?";

fn corner() -> Plan {
    Plan::from_lines(NOTES)
}

fn is_noted(shown: &Shown) -> bool {
    matches!(shown, Shown::Plan { plan, .. } if !plan.is_empty())
}

/// The system message of what the model was asked, and all of it in one.
fn asked(model: &Scripted, at: usize) -> (String, String) {
    let asked = model.asked.lock().unwrap();
    let all: Vec<&str> = asked[at].iter().map(|m| m.content.as_str()).collect();
    (all[0].to_string(), all.join("\n---\n"))
}

#[tokio::test(start_paused = true)]
async fn a_plan_begins_in_words_and_its_notes_go_with_every_answer() {
    let mut room = room(&[
        "What should it solve?",
        NOTES,
        "Paint comes last.",
        NOTES,
        NOTES,
    ]);
    room.heard(1, "Let's plan the reading corner.");
    let Shown::Plan { on, plan } = room.until(|s| matches!(s, Shown::Plan { .. })).await else {
        unreachable!()
    };
    assert!(on && plan.is_empty());
    assert_eq!(room.voice.recv().await, Some(Command::Patient { on: true }));
    assert_eq!(room.hear_out().await, "What should it solve?");
    room.until(is_noted).await;
    room.heard(2, "When do we paint?");
    assert_eq!(room.hear_out().await, "Paint comes last.");
    room.until(|s| matches!(s, Shown::Line { n: 4, .. })).await;
    let (ended, hq, model) = room.end().await;
    assert_eq!(ended, Ended::Saved);
    assert_eq!(
        *hq.looked.lock().unwrap(),
        ["reading corner", "When do we paint?"],
        "HQ reads up on it, and on what they ask"
    );
    assert!(asked(&model, 0).0.contains("thinking a plan through"));
    let (_, scribe) = asked(&model, 1);
    assert!(scribe.contains("Owner: Let's plan the reading corner.\nHQ: What should it solve?"));
    let (_, second) = asked(&model, 2);
    let (notes, words) = (
        second.find("DECIDED: Two shelves."),
        second.find("When do we"),
    );
    assert!(notes.is_some() && notes < words, "{second}");
    assert_eq!(hq.noted.lock().unwrap().first(), Some(&corner()));
    let closed = hq.closed.lock().unwrap().clone().unwrap();
    assert_eq!(closed.decided, ["Two shelves."]);
    assert_eq!(closed.open, ["Who paints it?"]);
}

#[tokio::test(start_paused = true)]
async fn an_ordinary_talk_keeps_no_notes() {
    let mut room = room(&["At five.", "Any time.", "NONE"]);
    room.heard(1, "When does the garage close?");
    room.hear_out().await;
    room.heard(2, "Thanks");
    room.hear_out().await;
    let (_, hq, model) = room.end().await;
    assert!(hq.noted.lock().unwrap().is_empty());
    assert_eq!(
        model.asked.lock().unwrap().len(),
        3,
        "two answers and what it came to"
    );
}

#[tokio::test(start_paused = true)]
async fn notes_never_hold_what_was_said_off_the_record() {
    let mut room = room(&["Go on.", "I see.", NOTES, NOTES]);
    room.act(Act::Plan { on: true });
    let what = room.hear_out().await;
    assert!(what.contains("What are we planning"), "{what}");
    room.act(Act::OffRecord { on: true });
    room.heard(1, "My neighbour is ill");
    room.hear_out().await;
    room.act(Act::OffRecord { on: false });
    room.heard(2, "It needs two shelves");
    room.hear_out().await;
    room.until(is_noted).await;
    let (_, _, model) = room.end().await;
    let (_, scribe) = asked(&model, 2);
    assert!(
        scribe.contains("two shelves") && !scribe.contains("neighbour"),
        "{scribe}"
    );
}

#[tokio::test(start_paused = true)]
async fn an_earlier_plan_is_taken_up_before_the_first_answer() {
    let mut room = room(&["You still need a painter.", NOTES, NOTES]);
    *room.hq.earlier.lock().unwrap() = Some(corner());
    room.heard(1, "Let's carry on with the reading corner plan");
    assert_eq!(room.hear_out().await, "You still need a painter.");
    room.until(is_noted).await;
    let (_, _, model) = room.end().await;
    let (_, first) = asked(&model, 0);
    assert!(first.contains("The plan they want to go on with"));
    assert!(first.contains("OPEN: Who paints it?"));
}

#[tokio::test(start_paused = true)]
async fn a_plan_that_is_not_there_is_not_made_up() {
    let mut room = room(&["I found none. What is it about?", "", ""]);
    room.heard(1, "Let's go back to the plan");
    room.hear_out().await;
    let (_, hq, model) = room.end().await;
    assert!(asked(&model, 0).1.contains("HQ found no earlier plan"));
    assert!(hq.noted.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_talk_of_many_short_lines_stays_within_what_a_lent_model_takes() {
    let answers = ["Yes."; 60];
    let mut room = room(&answers);
    for turn in 1..=50 {
        room.heard(turn, "Right.");
        room.hear_out().await;
    }
    let (_, _, model) = room.end().await;
    let most = model.asked.lock().unwrap().iter().map(Vec::len).max();
    assert!(most.unwrap() <= 60, "{most:?}");
}
