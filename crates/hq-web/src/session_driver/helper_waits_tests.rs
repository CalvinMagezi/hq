//! Starts that waited for a helper slot.

use super::*;

fn state() -> (Arc<WsState>, String) {
    let vault = std::env::temp_dir().join(format!("hq-helper-waits-{}", uuid::Uuid::new_v4()));
    let state = Arc::new(WsState::new(vault, None));
    let main = state
        .db
        .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
        .unwrap();
    (state, main)
}

fn note(state: &WsState, thread: &str, args: Option<&str>, since: i64) {
    let noted = state
        .db
        .with_conn(|c| waits::note(c, thread, args, false, false, since))
        .unwrap();
    assert!(noted);
}

fn said(state: &WsState, thread: &str) -> Vec<hq_db::chat::StoredMessage> {
    state
        .db
        .with_conn(|c| hq_db::chat::get_messages_page(c, thread, 50, None))
        .unwrap()
}

fn in_line(state: &WsState, thread: &str) -> bool {
    state.db.with_conn(|c| waits::waiting(c, thread)).unwrap()
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[tokio::test]
async fn a_kept_start_is_run_without_a_tap_and_a_failure_is_said_in_its_chat() {
    let (state, main) = state();
    // The root folder is refused before any computer is asked, so nothing is launched here.
    let args = r#"{"harness":"claude-code","cwd":"/","prompt":"fix the build"}"#;
    note(&state, &main, Some(args), now());

    pass(&state).await;

    let messages = said(&state, &main);
    assert_eq!(messages.len(), 1);
    let line = &messages[0].message.content;
    assert!(line.starts_with(FAILED), "{line}");
    assert!(!in_line(&state, &main), "it is not tried for ever");
}

#[tokio::test]
async fn a_start_hq_did_not_keep_is_only_offered() {
    let (state, main) = state();
    note(&state, &main, None, now());

    pass(&state).await;

    let messages = said(&state, &main);
    assert_eq!(messages[0].message.content, FREE);
    assert_eq!(
        messages[0].meta.as_ref().unwrap()["quick_replies"],
        json!(["Start it"])
    );
    assert!(!in_line(&state, &main));
}

#[tokio::test]
async fn a_start_that_waited_a_day_is_given_up_out_loud() {
    let (state, main) = state();
    note(&state, &main, Some("{}"), now() - waits::GIVE_UP_SECS - 5);

    pass(&state).await;

    assert_eq!(said(&state, &main)[0].message.content, GAVE_UP);
    assert!(!in_line(&state, &main));
}

#[test]
fn how_a_start_went_decides_whether_it_keeps_its_place() {
    let (state, main) = state();
    note(&state, &main, Some("{}"), now());
    let claimed = || {
        let wait = state.db.with_conn(waits::list).unwrap().remove(0);
        assert!(state.db.with_conn(|c| waits::claim(c, wait.id)).unwrap());
        wait
    };

    assert!(!settle(&state, &claimed(), Waited::NoSlot));
    assert!(settle(&state, &claimed(), Waited::Later));
    assert!(said(&state, &main).is_empty());

    let wait = claimed();
    assert!(settle(&state, &wait, Waited::Started(Some("s1".into()))));
    assert_eq!(said(&state, &main)[0].message.content, STARTED);
    assert!(!in_line(&state, &main));
}

#[test]
fn a_stop_pressed_while_it_was_starting_leaves_nothing_said() {
    let (state, main) = state();
    note(&state, &main, Some("{}"), now());
    let wait = state.db.with_conn(waits::list).unwrap().remove(0);
    assert!(state.db.with_conn(|c| waits::claim(c, wait.id)).unwrap());
    state
        .db
        .with_conn(|c| waits::clear_thread(c, &main))
        .unwrap();

    settle(&state, &wait, Waited::Started(None));
    settle(&state, &wait, Waited::Failed("gone".into()));

    assert!(said(&state, &main).is_empty());
}
