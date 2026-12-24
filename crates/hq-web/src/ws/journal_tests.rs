use super::*;
use crate::ws::RESTART_NOTE;
use crate::ws::record::TurnRecord;
use hq_core::types::SessionEvent;
use std::sync::Mutex;

/// A server over `vault`, as a start of HQ makes it.
fn start(vault: &Path) -> WsState {
    let mut state = WsState::new(vault.to_path_buf(), None);
    state.open_reply_journal();
    state
}

fn thread(state: &WsState) -> String {
    state
        .db
        .with_conn(|c| chat::create_thread(c, "t", "user", "user"))
        .unwrap()
        .thread_id
}

fn ask(state: &WsState, thread: &str) -> String {
    state
        .db
        .with_conn(|c| chat::add_message(c, thread, "user", "question"))
        .unwrap()
        .message_id
}

fn saved(state: &WsState, thread: &str) -> Vec<(String, String)> {
    state
        .db
        .with_conn(|c| chat::get_messages(c, thread, 10))
        .unwrap()
        .into_iter()
        .map(|m| (m.role, m.content))
        .collect()
}

fn files(vault: &Path) -> usize {
    std::fs::read_dir(vault.join("_data/replies"))
        .unwrap()
        .flatten()
        .filter(|f| f.file_name() != ".lock")
        .count()
}

fn record(question: Option<String>, driver: Option<Value>) -> SharedRecord {
    let mut r = match driver {
        Some(d) => TurnRecord::with_driver(d),
        None => TurnRecord::default(),
    };
    r.set_user_message(question);
    Arc::new(Mutex::new(r))
}

fn pair(role: &str, text: &str) -> (String, String) {
    (role.into(), text.into())
}

#[tokio::test(start_paused = true)]
async fn a_reply_cut_by_a_kill_is_in_its_chat_after_the_next_start() {
    let vault = tempfile::tempdir().unwrap();
    let state = start(vault.path());
    let (written, silent, own) = (thread(&state), thread(&state), thread(&state));
    let half = record(Some(ask(&state, &written)), None);
    let none = record(Some(ask(&state, &silent)), None);
    let driver = record(None, Some(serde_json::json!({})));
    keep(&state, &written, &half);
    keep(&state, &silent, &none);
    keep(&state, &own, &driver);
    half.lock()
        .unwrap()
        .observe(&SessionEvent::TextDelta("Half an answer".into()));
    tokio::time::sleep(EVERY * 2).await;
    // The process is gone: its lock with it, the files stay.
    drop(state);

    let state = start(vault.path());
    let cut = format!("Half an answer\n\n{RESTART_NOTE}");
    assert_eq!(
        saved(&state, &written),
        [pair("user", "question"), pair("assistant", &cut)]
    );
    assert_eq!(
        saved(&state, &silent),
        [pair("user", "question"), pair("assistant", RESTART_NOTE)]
    );
    assert!(
        saved(&state, &own).is_empty(),
        "HQ's own turn leaves no line"
    );
    assert_eq!(files(vault.path()), 0);
}

#[tokio::test(start_paused = true)]
async fn a_reply_that_was_saved_leaves_no_file_and_is_not_saved_twice() {
    let vault = tempfile::tempdir().unwrap();
    let state = start(vault.path());
    let t = thread(&state);
    let done = record(Some(ask(&state, &t)), None);
    keep(&state, &t, &done);
    done.lock()
        .unwrap()
        .observe(&SessionEvent::TextDelta("Answer".into()));
    assert_eq!(files(vault.path()), 1);
    let path = vault.path().join("_data/replies/late.json");
    write(&path, &t, &done);
    crate::ws::save_reply(&state.db, &t, &done, None, false);
    assert_eq!(files(vault.path()), 1, "only the late copy is left");
    tokio::time::sleep(EVERY * 2).await;
    drop(state);

    let state = start(vault.path());
    assert_eq!(
        saved(&state, &t),
        [pair("user", "question"), pair("assistant", "Answer")]
    );
    assert_eq!(files(vault.path()), 0);
}

#[test]
fn a_message_that_was_still_waiting_follows_the_reply() {
    let vault = tempfile::tempdir().unwrap();
    let state = start(vault.path());
    let t = thread(&state);
    let question = ask(&state, &t);
    let entry = Entry {
        thread_id: t.clone(),
        reply: record(Some(question), None)
            .lock()
            .unwrap()
            .so_far()
            .unwrap(),
        waiting: vec![Waiting {
            text: "and Friday".into(),
            meta: None,
            via: "phone".into(),
            reply_to: None,
            claimed: None,
        }],
    };
    save(&state.db, entry).unwrap();
    assert_eq!(
        saved(&state, &t)[1..],
        [pair("assistant", RESTART_NOTE), pair("user", "and Friday")]
    );
}

#[test]
fn a_second_server_on_the_same_vault_leaves_the_files_alone() {
    let vault = tempfile::tempdir().unwrap();
    let first = start(vault.path());
    let t = thread(&first);
    write(
        &vault.path().join("_data/replies/a.json"),
        &t,
        &record(None, None),
    );
    let second = start(vault.path());
    assert!(second.reply_journal.is_none());
    assert_eq!(files(vault.path()), 1);
    assert!(saved(&second, &t).is_empty());
}
