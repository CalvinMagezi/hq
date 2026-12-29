//! A model call that fails after work was done, and the second try for a reply that gives up,
//! through the real loop.

use super::*;

type Step = Vec<Result<BackendEvent, BackendError>>;

const DONE: Result<BackendEvent, BackendError> = Ok(BackendEvent::Done);

fn says(text: &str) -> Step {
    vec![Ok(BackendEvent::TextDelta(text.into())), DONE]
}

fn looks() -> Step {
    vec![
        Ok(BackendEvent::ToolCallDelta {
            index: 0,
            id: Some("call_1".into()),
            name: Some("contract_tool".into()),
            arguments_delta: r#"{"host":"air"}"#.into(),
        }),
        DONE,
    ]
}

fn no_signal() -> Step {
    vec![Err(BackendError::Transient("network error: dns".into()))]
}

/// One run over scripted steps in the owner's chat: its result and the requests it made.
async fn run(
    steps: Vec<Step>,
    computers: Option<Vec<&str>>,
) -> (anyhow::Result<SessionResult>, Vec<BackendRequest>) {
    let backend = Arc::new(ScriptedBackend::new(BackendCapabilities::full_api(), steps));
    let mut agent = session(
        idle_provider(),
        vec![Box::new(ContractTool { cancel: None })],
    );
    agent.set_backend(backend.clone());
    if let Some(computers) = computers {
        agent.set_second_route(computers.into_iter().map(String::from).collect());
    }
    let result = agent.prompt_stream("find the session").await;
    let requests = backend.requests.lock().unwrap().clone();
    (result, requests)
}

fn last_note(request: &BackendRequest) -> String {
    request
        .messages
        .last()
        .map(|m| m.content.clone())
        .unwrap_or_default()
}

#[tokio::test]
async fn a_reply_that_gives_up_is_asked_for_another_route_once() {
    let steps = vec![
        looks(),
        says("I couldn't find that session on air."),
        looks(),
        says("I couldn't find it anywhere I looked."),
    ];
    let (result, requests) = run(steps, Some(vec!["air", "laptop"])).await;

    assert_eq!(
        result.unwrap().text(),
        "I couldn't find it anywhere I looked."
    );
    assert_eq!(requests.len(), 4, "asked once, not after every give-up");
    let note = last_note(&requests[2]);
    assert!(note.starts_with("[HQ]"), "{note}");
    assert!(note.contains("Computers up: air, laptop."), "{note}");
    assert!(note.contains("This run has used: air."), "{note}");
}

#[tokio::test]
async fn a_reply_that_only_says_what_it_will_do_is_carried_through() {
    let steps = vec![
        says("Let me check the session on air."),
        looks(),
        says("It is running."),
    ];
    let (result, requests) = run(steps, Some(vec!["air"])).await;

    let text = result.unwrap().text().to_string();
    assert!(text.ends_with("It is running."), "{text}");
    assert_eq!(requests.len(), 3);
    assert!(last_note(&requests[1]).contains("a step you have not taken"));
}

#[tokio::test]
async fn a_session_that_is_not_the_owners_chat_ends_as_before() {
    let steps = vec![looks(), says("I couldn't find that session.")];
    let (result, requests) = run(steps, None).await;
    assert_eq!(result.unwrap().text(), "I couldn't find that session.");
    assert_eq!(requests.len(), 2);
}

#[tokio::test(start_paused = true)]
async fn the_first_answer_stands_when_asking_again_fails() {
    let steps = vec![
        looks(),
        says("I couldn't find that session."),
        vec![Err(BackendError::Auth("out of credit".into()))],
    ];
    let (result, _) = run(steps, Some(vec![])).await;
    assert!(matches!(
        result.unwrap(),
        SessionResult::Complete(t) if t == "I couldn't find that session."
    ));
}

#[tokio::test(start_paused = true)]
async fn a_lost_connection_mid_run_is_waited_out() {
    let steps = vec![looks(), no_signal(), no_signal(), says("Done.")];
    let (result, requests) = run(steps, None).await;
    assert_eq!(result.unwrap().text(), "Done.");
    assert_eq!(requests.len(), 4);
}

#[tokio::test(start_paused = true)]
async fn a_connection_that_stays_down_ends_the_run_after_three_more_tries() {
    let steps = vec![looks(), no_signal(), no_signal(), no_signal(), no_signal()];
    let (result, requests) = run(steps, None).await;
    assert!(result.is_err());
    assert_eq!(requests.len(), 5);
}

#[tokio::test]
async fn a_failed_first_call_is_not_waited_on() {
    let (result, requests) = run(vec![no_signal()], None).await;
    assert!(result.is_err());
    assert_eq!(requests.len(), 1);
}
