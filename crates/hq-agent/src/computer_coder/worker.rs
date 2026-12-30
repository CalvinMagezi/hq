//! The computer's side (`hq code-worker`): one coder child in the current folder, whose model
//! calls go to HQ as lines.

use super::{FromWorker, ToWorker, WireReply, WireRequest};
use crate::agents::{AgentService, ChildExecContext, ChildPlan, ChildRequest, ChildStatus};
use crate::bash_sandbox::BashSettings;
use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use hq_core::config::BashSandboxMode;
use hq_core::types::{EnvelopeKind, SecurityProfile, SessionEvent, SubagentType};
use hq_llm::provider::{ChatRequest, ChatResponse, ChunkStream, LlmProvider};
use hq_tools::harness_session::edge::snapshot::{self, FilePatch};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

/// Largest changed file sent back to HQ.
const MAX_FILE_BYTES: u64 = 1024 * 1024;

type Waiting = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<WireReply, String>>>>>;

/// The model as this computer sees it: a line out, a line back.
struct HubModel {
    out: mpsc::UnboundedSender<FromWorker>,
    waiting: Waiting,
    next: AtomicU64,
}

#[async_trait]
impl LlmProvider for HubModel {
    fn name(&self) -> &str {
        "hub"
    }

    async fn chat(&self, request: &ChatRequest) -> Result<ChatResponse> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.waiting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        self.out
            .send(FromWorker::Model {
                id,
                request: WireRequest {
                    messages: request.messages.clone(),
                    tools: request.tools.clone(),
                    temperature: request.temperature,
                    max_tokens: request.max_tokens,
                },
            })
            .map_err(|_| anyhow!("HQ is not listening"))?;
        match rx.await {
            Ok(Ok(reply)) => Ok(reply.into()),
            Ok(Err(message)) => bail!("{message}"),
            Err(_) => bail!("HQ went away before it answered"),
        }
    }

    async fn chat_stream(&self, request: &ChatRequest) -> Result<ChunkStream> {
        Ok(hq_llm::response_to_stream(self.chat(request).await?))
    }
}

async fn git_paths(checkout: &Path) -> Result<Vec<String>> {
    let out = tokio::process::Command::new("git")
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(["status", "--porcelain=v1", "-z", "-uall", "--no-renames"])
        .current_dir(checkout)
        .output()
        .await
        .context("running git status")?;
    if !out.status.success() {
        bail!(
            "git status failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out
        .stdout
        .split(|b| *b == 0)
        .filter_map(|entry| entry.get(3..))
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect())
}

/// What HQ needs to make its checkout match this one: every file git reports as changed, and
/// every one HQ sent, whatever it holds now.
async fn changes(checkout: &Path, sent: &[FilePatch]) -> Result<(Vec<FilePatch>, Vec<String>)> {
    let mut paths: BTreeSet<String> = sent.iter().map(|p| p.path().to_string()).collect();
    paths.extend(git_paths(checkout).await?);
    let (mut patches, mut skipped) = (Vec::new(), Vec::new());
    for path in paths {
        let full = checkout.join(&path);
        match std::fs::symlink_metadata(&full) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                patches.push(FilePatch::Delete { path });
            }
            Ok(m) if m.is_file() && m.len() <= MAX_FILE_BYTES => {
                match String::from_utf8(std::fs::read(&full)?) {
                    Ok(content) => patches.push(FilePatch::Write { path, content }),
                    Err(_) => skipped.push(path),
                }
            }
            _ => skipped.push(path),
        }
    }
    Ok((patches, skipped))
}

async fn work(
    checkout: PathBuf,
    init: ToWorker,
    model: Arc<HubModel>,
    out: mpsc::UnboundedSender<FromWorker>,
) -> Result<FromWorker> {
    let ToWorker::Init {
        id,
        task,
        brief,
        changes: sent,
        timeout_secs,
    } = init
    else {
        bail!("the first line must start the work");
    };
    snapshot::apply(&checkout, &sent).context("applying what the session had changed")?;
    let scratch = tempfile::tempdir().context("making a scratch folder")?;
    let service = AgentService::new(
        model,
        scratch.path().to_path_buf(),
        vec![checkout.clone()],
        crate::session::SessionConfig {
            model: "hub".into(),
            ..Default::default()
        },
        SecurityProfile::Guarded,
        // One level only: this child may not start children of its own.
        0,
        1,
        Duration::from_secs(timeout_secs),
    )
    // The host put this whole process behind a wall, and one wall cannot be made inside another.
    .with_bash_settings(BashSettings {
        sandbox: BashSandboxMode::Off,
        ..BashSettings::default()
    });
    let mut child = ChildRequest::new(id, task);
    child.agent_type = SubagentType::Coder;
    child.context = Some(brief);
    let sink = Arc::new(move |e: hq_core::types::SessionEventEnvelope| {
        if let EnvelopeKind::Session(SessionEvent::ToolStart {
            tool_name,
            arguments,
            ..
        }) = &e.kind
        {
            let _ = out.send(FromWorker::Tool {
                name: tool_name.clone(),
                arguments: arguments.clone(),
            });
        }
    });
    let ctx = ChildExecContext {
        envelope_sink: Some(sink),
        ..Default::default()
    };
    let outcome = service
        .execute(ChildPlan::single(child), ctx)
        .await
        .into_iter()
        .next()
        .context("the coder returned nothing")?;
    if !matches!(outcome.status, ChildStatus::Completed) {
        let why = outcome
            .error
            .unwrap_or_else(|| outcome.output.chars().take(400).collect());
        bail!("the coder run ended without success: {why}");
    }
    let (changes, skipped) = changes(&checkout, &sent).await?;
    Ok(FromWorker::Done {
        summary: outcome.output,
        changes,
        skipped,
    })
}

/// Runs one job in `checkout`, which must also be this process's current folder, where the
/// child's commands start. The first line from `lines` starts it, the last one written to
/// `out` is [`FromWorker::Done`] or [`FromWorker::Failed`]. Ends early when `lines` closes.
pub async fn serve(
    checkout: PathBuf,
    mut lines: mpsc::UnboundedReceiver<ToWorker>,
    out: mpsc::UnboundedSender<FromWorker>,
) {
    let Some(init) = lines.recv().await else {
        return;
    };
    let waiting = Waiting::default();
    let model = Arc::new(HubModel {
        out: out.clone(),
        waiting: waiting.clone(),
        next: AtomicU64::new(1),
    });
    let replies = async {
        while let Some(line) = lines.recv().await {
            let (id, answer) = match line {
                ToWorker::Reply { id, reply } => (id, Ok(*reply)),
                ToWorker::Refused { id, message } => (id, Err(message)),
                ToWorker::Init { .. } => continue,
            };
            let asked = waiting
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            if let Some(asked) = asked {
                let _ = asked.send(answer);
            }
        }
    };
    let last = tokio::select! {
        done = work(checkout, init, model, out.clone()) => done,
        () = replies => return,
    };
    let _ = out.send(last.unwrap_or_else(|e| FromWorker::Failed {
        message: format!("{e:#}"),
    }));
}

/// [`serve`] over this process's standard input and output, one JSON line each way. Standard
/// output carries nothing else.
pub async fn serve_stdio(checkout: PathBuf) {
    use std::io::{BufRead, Write};
    let (in_tx, in_rx) = mpsc::unbounded_channel();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<FromWorker>();
    // A plain thread: a read of standard input cannot be cancelled, and must not hold up the end.
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let Ok(message) = serde_json::from_str::<ToWorker>(&line) else {
                break;
            };
            if in_tx.send(message).is_err() {
                break;
            }
        }
    });
    let writer = tokio::spawn(async move {
        while let Some(message) = out_rx.recv().await {
            let Ok(line) = serde_json::to_string(&message) else {
                continue;
            };
            let mut out = std::io::stdout().lock();
            if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
                break;
            }
        }
    });
    serve(checkout, in_rx, out_tx).await;
    let _ = writer.await;
}
