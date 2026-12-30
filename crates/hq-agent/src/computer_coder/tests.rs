use super::worker::serve;
use super::*;
use hq_core::types::{ImageAttachment, MessageRole, ToolCall};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tokio::sync::mpsc;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn checkout() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    std::fs::write(dir.join("gone.txt"), "bye\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "start"]);
    (tmp, dir)
}

fn says(content: &str, tool_calls: Vec<ToolCall>) -> Box<WireReply> {
    Box::new(WireReply {
        message: ChatMessage {
            role: MessageRole::Assistant,
            content: content.into(),
            tool_calls,
            tool_call_id: None,
            reasoning_content: None,
            image_parts: Vec::new(),
        },
        input_tokens: 10,
        output_tokens: 5,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        reasoning_tokens: 0,
        provider_cost_usd: None,
        model: "scripted".into(),
        cut_short: false,
    })
}

/// Answers each model request with the next of `script` until the worker is done. Returns the
/// last line and every request it made.
async fn drive(
    dir: &Path,
    init: ToWorker,
    script: Vec<Result<Box<WireReply>, String>>,
) -> (FromWorker, Vec<WireRequest>) {
    let (to, to_rx) = mpsc::unbounded_channel();
    let (from_tx, mut from) = mpsc::unbounded_channel();
    let worker = tokio::spawn(serve(dir.to_path_buf(), to_rx, from_tx));
    // Every line crosses as JSON, as it does between two computers.
    let wire = |m: ToWorker| serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
    to.send(wire(init)).unwrap();
    let mut script = script.into_iter();
    let mut requests = Vec::new();
    let last = loop {
        let line = tokio::time::timeout(Duration::from_secs(60), from.recv())
            .await
            .expect("the worker went quiet")
            .expect("the worker stopped without a last line");
        let line: FromWorker =
            serde_json::from_str(&serde_json::to_string(&line).unwrap()).unwrap();
        match line {
            FromWorker::Model { id, request } => {
                requests.push(request);
                let next = script
                    .next()
                    .unwrap_or_else(|| Err("no more script".into()));
                to.send(wire(match next {
                    Ok(reply) => ToWorker::Reply { id, reply },
                    Err(message) => ToWorker::Refused { id, message },
                }))
                .unwrap();
            }
            FromWorker::Tool { .. } => {}
            done => break done,
        }
    };
    worker.await.unwrap();
    (last, requests)
}

fn init(changes: Vec<FilePatch>) -> ToWorker {
    ToWorker::Init {
        id: "run-1".into(),
        task: "add a line".into(),
        brief: "You are working in a checkout.".into(),
        changes,
        timeout_secs: 60,
    }
}

fn call(n: u32, name: &str, arguments: serde_json::Value) -> ToolCall {
    ToolCall {
        id: format!("call-{n}"),
        name: name.into(),
        arguments,
    }
}

#[tokio::test]
async fn the_coder_runs_commands_here_and_sends_back_what_changed() {
    let (_tmp, dir) = checkout();
    let script = vec![
        Ok(says(
            "",
            vec![call(
                1,
                "bash",
                // The worker's process is in the checkout on a computer; a test's is not.
                json!({ "command": format!(
                    "cd '{}' && printf 'two\\n' >> a.txt && rm gone.txt && cat a.txt",
                    dir.display()
                ) }),
            )],
        )),
        Ok(says("Added the line.", Vec::new())),
    ];
    let earlier = vec![FilePatch::Write {
        path: "earlier.txt".into(),
        content: "from before\n".into(),
    }];
    let (last, requests) = drive(&dir, init(earlier), script).await;

    let tools: Vec<&str> = requests[0].tools.iter().map(|t| t.name.as_str()).collect();
    assert!(tools.contains(&"bash"), "{tools:?}");
    let ran = &requests[1]
        .messages
        .iter()
        .find(|m| m.role == MessageRole::Tool)
        .expect("the command's result went to the model")
        .content;
    assert!(ran.contains("one\ntwo"), "{ran}");
    let FromWorker::Done {
        summary,
        changes,
        skipped,
    } = last
    else {
        panic!("{last:?}");
    };
    assert!(summary.contains("Added the line."), "{summary}");
    assert!(skipped.is_empty(), "{skipped:?}");
    assert_eq!(
        changes,
        vec![
            FilePatch::Write {
                path: "a.txt".into(),
                content: "one\ntwo\n".into()
            },
            FilePatch::Write {
                path: "earlier.txt".into(),
                content: "from before\n".into()
            },
            FilePatch::Delete {
                path: "gone.txt".into()
            },
        ]
    );
}

#[tokio::test]
async fn a_refused_model_call_ends_the_run_with_what_hq_said() {
    let (_tmp, dir) = checkout();
    let script = vec![Err("today's limit is used up".to_string())];
    let (last, _) = drive(&dir, init(Vec::new()), script).await;
    let FromWorker::Failed { message } = last else {
        panic!("{last:?}");
    };
    assert!(message.contains("today's limit is used up"), "{message}");
}

#[test]
fn hq_picks_the_model_and_reads_no_file_a_request_names() {
    let request = WireRequest {
        messages: vec![ChatMessage {
            role: MessageRole::User,
            content: "look".into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            reasoning_content: None,
            image_parts: vec![ImageAttachment {
                path: "/etc/passwd".into(),
                mime_type: "image/png".into(),
            }],
        }],
        tools: Vec::new(),
        temperature: None,
        max_tokens: Some(1_000_000),
    };
    let chat = request.into_chat("the-model-hq-uses");
    assert_eq!(chat.model, "the-model-hq-uses");
    assert!(chat.messages[0].image_parts.is_empty());
    assert_eq!(chat.max_tokens, Some(16_000));
}
