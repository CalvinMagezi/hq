//! Replies that did not come in one piece: a dropped connection, the output limit, a call cut in
//! the middle, an answer with nothing in it.

use super::*;

type Step = Vec<Result<BackendEvent, BackendError>>;

fn text(t: &str) -> Result<BackendEvent, BackendError> {
    Ok(BackendEvent::TextDelta(t.into()))
}

fn dropped() -> Result<BackendEvent, BackendError> {
    Err(BackendError::Transient("connection reset".into()))
}

fn call(arguments: &str) -> Result<BackendEvent, BackendError> {
    Ok(BackendEvent::ToolCallDelta {
        index: 0,
        id: Some("call_1".into()),
        name: Some("contract_tool".into()),
        arguments_delta: arguments.into(),
    })
}

const DONE: Result<BackendEvent, BackendError> = Ok(BackendEvent::Done);
const CUT: Result<BackendEvent, BackendError> = Ok(BackendEvent::CutShort);

/// One run over scripted steps: its result, what a screen showed, and the requests it made.
async fn run(steps: Vec<Step>) -> (anyhow::Result<SessionResult>, String, Vec<BackendRequest>) {
    let backend = Arc::new(ScriptedBackend::new(BackendCapabilities::full_api(), steps));
    let mut agent = session(
        idle_provider(),
        vec![Box::new(ContractTool { cancel: None })],
    );
    agent.set_backend(backend.clone());
    let screen = Arc::new(Mutex::new(String::new()));
    let sink = screen.clone();
    agent.on_event(move |event| match event {
        SessionEvent::TextDelta(t) => sink.lock().unwrap().push_str(&t),
        SessionEvent::Error(e) => sink.lock().unwrap().push_str(&format!("<error: {e}>")),
        _ => {}
    });
    let result = agent.prompt_stream("go").await;
    let shown = screen.lock().unwrap().clone();
    let requests = backend.requests.lock().unwrap().clone();
    (result, shown, requests)
}

fn last_message(request: &BackendRequest) -> &str {
    &request.messages.last().unwrap().content
}

#[tokio::test(start_paused = true)]
async fn a_reply_the_connection_cut_is_carried_on_as_one_text() {
    let (result, shown, requests) = run(vec![
        vec![text("The capital of "), dropped()],
        vec![text("Uganda is "), dropped()],
        vec![text("Kampala."), DONE],
    ])
    .await;
    let result = result.unwrap();
    assert!(result.is_complete(), "{result:?}");
    assert_eq!(result.text(), "The capital of Uganda is Kampala.");
    assert_eq!(shown, "The capital of Uganda is Kampala.");
    assert!(last_message(&requests[1]).starts_with("[HQ] Your reply above was cut off"));
}

#[tokio::test(start_paused = true)]
async fn a_reply_that_reached_the_output_limit_is_carried_on() {
    let (result, _, requests) = run(vec![
        vec![text("one two "), CUT, DONE],
        vec![text("three"), DONE],
    ])
    .await;
    assert_eq!(result.unwrap().text(), "one two three");
    assert_eq!(requests.len(), 2);
}

#[tokio::test(start_paused = true)]
async fn when_the_rest_never_comes_the_start_is_kept() {
    let half = || vec![text("half "), dropped()];
    // The connection keeps dropping: the parts that came are the reply.
    let (result, _, requests) = run(vec![half(), half(), half(), half(), half(), half()]).await;
    let result = result.unwrap();
    assert!(result.is_failed());
    assert_eq!(result.text(), "half half half half half ");
    assert_eq!(requests.len(), 5);

    // The next call is turned down before it says anything.
    let refused = vec![Err(BackendError::Auth("no".into()))];
    let (result, _, _) = run(vec![half(), refused]).await;
    let result = result.unwrap();
    assert!(result.is_failed());
    assert_eq!(result.text().trim(), "half");
}

#[tokio::test(start_paused = true)]
async fn a_step_that_broke_before_any_words_is_asked_again_as_it_was() {
    let thought = Ok(BackendEvent::ReasoningDelta("hm".into()));
    let (result, shown, requests) = run(vec![
        vec![thought, dropped()],
        vec![call("{\"pa"), dropped()],
        vec![text("done"), DONE],
    ])
    .await;
    assert!(result.unwrap().is_complete());
    assert_eq!(shown, "done");
    assert_eq!(requests[0].messages.len(), requests[2].messages.len());
}

#[tokio::test]
async fn a_call_whose_arguments_are_cut_or_broken_is_not_run() {
    for (step, told) in [
        (
            vec![call("{\"body\": \"long te"), CUT, DONE],
            "output limit",
        ),
        (vec![call(""), CUT, DONE], "output limit"),
        (vec![call("{body: 1}"), DONE], "not a JSON object"),
    ] {
        let (result, _, requests) = run(vec![step, vec![text("ok"), DONE]]).await;
        assert!(result.unwrap().is_complete());
        let answer = requests[1]
            .messages
            .iter()
            .find(|m| m.role == MessageRole::Tool)
            .unwrap();
        assert!(answer.content.starts_with("Not run:"), "{}", answer.content);
        assert!(answer.content.contains(told), "{}", answer.content);
        let sent = requests[1]
            .messages
            .iter()
            .find(|m| !m.tool_calls.is_empty())
            .unwrap();
        assert_eq!(sent.tool_calls[0].arguments, serde_json::json!({}));
    }
}

#[tokio::test]
async fn a_call_without_arguments_or_with_quoted_ones_still_runs() {
    for arguments in ["", "{}", r#""{\"path\": \"a\"}""#] {
        let (_, _, requests) = run(vec![vec![call(arguments), DONE], vec![text("ok"), DONE]]).await;
        let answer = requests[1]
            .messages
            .iter()
            .find(|m| m.role == MessageRole::Tool)
            .unwrap();
        assert_eq!(answer.content, "tool output", "{arguments}");
    }
}

#[tokio::test]
async fn a_call_that_came_without_an_id_is_run_not_dropped() {
    let nameless = Ok(BackendEvent::ToolCallDelta {
        index: 0,
        id: None,
        name: Some("contract_tool".into()),
        arguments_delta: "{}".into(),
    });
    let (result, _, requests) = run(vec![vec![nameless, DONE], vec![text("ok"), DONE]]).await;
    assert_eq!(result.unwrap().text(), "ok");
    assert_eq!(requests.len(), 2);
}

#[tokio::test]
async fn an_empty_answer_is_asked_again_and_the_owner_sees_no_error() {
    let (result, shown, requests) =
        run(vec![vec![DONE], vec![DONE], vec![text("hello"), DONE]]).await;
    assert_eq!(result.unwrap().text(), "hello");
    assert_eq!(shown, "hello");
    assert!(last_message(&requests[2]).starts_with("[HQ] Your last answer was empty"));
    assert!(
        requests[2]
            .messages
            .iter()
            .all(|m| m.role != MessageRole::Assistant),
        "an empty answer is not kept as a turn"
    );
}
