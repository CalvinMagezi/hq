//! HQ's coder on another computer, end to end: the real `hq host serve`, the real
//! `hq code-worker` behind the real wall, and HQ's side answering its model calls with a scripted
//! model. Only the network between the two computers is missing. It needs a working sandbox
//! program (`sandbox-exec` on macOS, `bwrap` on Linux); without one only the refusal is checked.
#![cfg(unix)]

use anyhow::Result;
use async_trait::async_trait;
use hq_agent::computer_coder::hub::{Caps, Hub};
use hq_core::types::{ChatMessage, MessageRole, ToolCall};
use hq_llm::provider::{ChatRequest, ChatResponse, ChunkStream, LlmProvider};
use hq_tools::agent_host::{Host, NativeBackend};
use hq_tools::harness_session::edge::machine::{CoderRun, OnComputer};
use hq_tools::harness_session::edge::snapshot::FilePatch;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(60);
const SECRET: &str = "OPERATOR-TOKEN-VALUE";

/// Says each of `says` in turn and keeps every request.
struct Scripted {
    says: Mutex<Vec<(String, Vec<ToolCall>)>>,
    asked: Mutex<Vec<ChatRequest>>,
}

#[async_trait]
impl LlmProvider for Scripted {
    fn name(&self) -> &str {
        "scripted"
    }

    async fn chat(&self, request: &ChatRequest) -> Result<ChatResponse> {
        self.asked.lock().unwrap().push(request.clone());
        let mut says = self.says.lock().unwrap();
        anyhow::ensure!(!says.is_empty(), "the script is over");
        let (content, tool_calls) = says.remove(0);
        Ok(ChatResponse {
            message: ChatMessage {
                role: MessageRole::Assistant,
                content,
                tool_calls,
                tool_call_id: None,
                reasoning_content: None,
                image_parts: Vec::new(),
            },
            input_tokens: 1000,
            output_tokens: 50,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            provider_cost_usd: None,
            model: "scripted-model".into(),
            cut_short: false,
        })
    }

    async fn chat_stream(&self, request: &ChatRequest) -> Result<ChunkStream> {
        Ok(hq_llm::response_to_stream(self.chat(request).await?))
    }
}

fn scripted(command: String) -> Arc<Scripted> {
    Arc::new(Scripted {
        says: Mutex::new(vec![
            (
                String::new(),
                vec![ToolCall {
                    id: "call-1".into(),
                    name: "bash".into(),
                    arguments: json!({ "command": command }),
                }],
            ),
            ("Added the line.".to_string(), Vec::new()),
        ]),
        asked: Mutex::new(Vec::new()),
    })
}

struct Served(Child);

impl Drop for Served {
    fn drop(&mut self) {
        let _ = Command::new("kill").arg(self.0.id().to_string()).status();
        let _ = self.0.wait();
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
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
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// The computer and HQ's own copy of the same repository, in one folder that is not under
/// `/tmp`, which the wall replaces.
struct Place {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    theirs: PathBuf,
    ours: PathBuf,
    commit: String,
    host: Host,
    _served: Served,
}

fn place() -> Place {
    let tmp = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (home, theirs, ours, run) = (
        base.join("home"),
        base.join("theirs"),
        base.join("ours"),
        base.join("run"),
    );
    std::fs::create_dir_all(home.join(".hq")).unwrap();
    std::fs::write(home.join(".hq/private.txt"), SECRET).unwrap();
    std::fs::create_dir_all(&theirs).unwrap();
    git(&theirs, &["init", "-q", "-b", "main"]);
    std::fs::write(theirs.join("a.txt"), "one\n").unwrap();
    git(&theirs, &["add", "-A"]);
    git(&theirs, &["commit", "-q", "-m", "start"]);
    let commit = git(&theirs, &["rev-parse", "HEAD"]);
    git(&base, &["clone", "-q", "theirs", "ours"]);

    let log = std::fs::File::create(base.join("host.log")).unwrap();
    let served = Served(
        Command::new(env!("CARGO_BIN_EXE_hq"))
            .args(["host", "serve", "--dir"])
            .arg(&run)
            .env("HOME", &home)
            .env_remove("HQ_CONFIG_PATH")
            .env_remove("HQ_VAULT_PATH")
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + WAIT;
    while hq_host::Client::connect(&run).is_err() {
        assert!(Instant::now() < deadline, "the host did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
    Place {
        _tmp: tmp,
        home,
        theirs,
        ours,
        commit,
        host: Arc::new(NativeBackend::new(run)),
        _served: served,
    }
}

impl Place {
    fn run(&self) -> CoderRun {
        CoderRun {
            session_id: "edge-test".into(),
            checkout: self.ours.clone(),
            goal: "add a line to a.txt".into(),
            ci_tail: None,
            steering: Vec::new(),
            source: "example/repo".into(),
            model: None,
            attempt: 0,
            syntax: None,
            computer: None,
        }
    }

    fn computer(&self) -> OnComputer {
        OnComputer {
            host: "desk".into(),
            folder: self.theirs.display().to_string(),
            commit: self.commit.clone(),
            changes: vec![FilePatch::Write {
                path: "earlier.txt".into(),
                content: "from before\n".into(),
            }],
        }
    }

    async fn go(
        &self,
        provider: Arc<Scripted>,
        caps: Caps,
    ) -> Result<hq_tools::harness_session::edge::machine::CoderDone> {
        let hub = Hub {
            db: Arc::new(hq_db::Database::open_memory()?),
            provider,
            model: "the-model-hq-uses".into(),
            caps,
        };
        hub.run(
            self.host.clone(),
            &self.computer(),
            &self.run(),
            "Work in the checkout.".into(),
            WAIT,
        )
        .await
    }

    /// Worktrees the computer's checkout still knows of, besides itself. Closing is done from a
    /// thread of its own, so it is waited for.
    fn left_over(&self) -> usize {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let n = git(&self.theirs, &["worktree", "list"]).lines().count() - 1;
            if n == 0 || Instant::now() > deadline {
                return n;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_coder_on_a_computer_runs_commands_there_and_hqs_copy_gets_the_change() {
    let place = place();
    let secret = place.home.join(".hq/private.txt");
    let model = scripted(format!(
        "echo two >> a.txt; cat '{}'; echo ran-$((6*7))",
        secret.display()
    ));
    let done = place.go(model.clone(), Caps::default()).await;
    if hq_sandbox::backend().is_none() {
        let e = format!("{:#}", done.unwrap_err());
        assert!(e.contains("sandbox"), "{e}");
        return;
    }
    let done = done.unwrap();
    assert!(done.summary.contains("Added the line."), "{}", done.summary);
    assert_eq!((done.tokens_in, done.tokens_out), (2000, 100));
    assert_eq!(done.model, "scripted-model");

    let asked = model.asked.lock().unwrap().clone();
    assert!(asked.iter().all(|r| r.model == "the-model-hq-uses"));
    let ran = &asked[1]
        .messages
        .iter()
        .find(|m| m.role == MessageRole::Tool)
        .expect("the command's result went to the model")
        .content;
    assert!(ran.contains("ran-42"), "{ran}");
    assert!(
        !ran.contains(SECRET),
        "the wall let HQ's files be read: {ran}"
    );

    let ours = |f: &str| std::fs::read_to_string(place.ours.join(f)).unwrap();
    assert_eq!(ours("a.txt"), "one\ntwo\n");
    assert_eq!(ours("earlier.txt"), "from before\n");
    assert_eq!(
        std::fs::read_to_string(place.theirs.join("a.txt")).unwrap(),
        "one\n",
        "the computer's own checkout is not touched"
    );
    assert_eq!(place.left_over(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_at_its_limit_gets_no_more_of_the_model_and_leaves_nothing_behind() {
    if hq_sandbox::backend().is_none() {
        return;
    }
    let place = place();
    let model = scripted("echo two >> a.txt".into());
    let caps = Caps {
        calls: 1,
        ..Caps::default()
    };
    let e = format!("{:#}", place.go(model.clone(), caps).await.unwrap_err());
    assert!(e.contains("limit"), "{e}");
    assert_eq!(model.asked.lock().unwrap().len(), 1);
    assert_eq!(
        std::fs::read_to_string(place.ours.join("a.txt")).unwrap(),
        "one\n",
        "a run that did not finish changes nothing on HQ's side"
    );
    assert_eq!(place.left_over(), 0);
}
