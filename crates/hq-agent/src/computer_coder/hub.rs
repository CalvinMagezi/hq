//! HQ's side of a coder run on another computer: it starts the worker, answers its model calls
//! with HQ's own provider and brings the changes back into HQ's checkout.

use super::{FromWorker, ToWorker, WireReply, WireRequest};
use anyhow::{Context, Result, anyhow, bail};
use hq_db::Database;
use hq_llm::provider::LlmProvider;
use hq_tools::agent_host::Host;
use hq_tools::harness_session::edge::logs;
use hq_tools::harness_session::edge::machine::{CoderDone, CoderRun, ModelUnavailable, OnComputer};
use hq_tools::harness_session::edge::{live::classify_unavailable, snapshot};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How much of one line HQ sends per call: the host reads a request of at most 1 MB.
const PIECE: usize = 256 * 1024;
/// The longest line HQ reads from the computer.
const MAX_LINE: usize = 8 * 1024 * 1024;

/// What one run may spend, and all such runs in a day.
#[derive(Debug, Clone, Copy)]
pub struct Caps {
    pub calls: u32,
    pub run_tokens: i64,
    pub day_tokens: i64,
}

impl Default for Caps {
    fn default() -> Self {
        Self {
            calls: 100,
            run_tokens: 3_000_000,
            day_tokens: 8_000_000,
        }
    }
}

/// What the run has spent, and on which model.
#[derive(Default)]
struct Spent {
    calls: u32,
    tokens_in: i64,
    tokens_out: i64,
    cost_usd: f64,
    model: String,
}

/// Closes the job however the run ends, including a stop that drops this future.
struct Job {
    host: Host,
    id: String,
}

impl Drop for Job {
    fn drop(&mut self) {
        let (host, params) = (self.host.clone(), json!({ "job": self.id }));
        // A dropped future cannot wait, so the call goes from a thread of its own.
        std::thread::spawn(move || {
            if let Err(e) = host.coder("coder.close", &params) {
                tracing::warn!(error = %e, "a coder job was not closed; the host ends it when quiet");
            }
        });
    }
}

async fn ask(host: &Host, method: &'static str, params: Value) -> Result<Value> {
    let host = host.clone();
    Ok(tokio::task::spawn_blocking(move || host.coder(method, &params)).await??)
}

async fn send(host: &Host, job: &str, message: &ToWorker) -> Result<()> {
    let line = serde_json::to_string(message)?;
    let mut at = 0;
    loop {
        let mut end = (at + PIECE).min(line.len());
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        let last = end == line.len();
        ask(
            host,
            "coder.send",
            json!({ "job": job, "piece": &line[at..end], "last": last }),
        )
        .await?;
        if last {
            return Ok(());
        }
        at = end;
    }
}

/// The next line from the computer, or `None` when it has said nothing for a while.
async fn receive(host: &Host, job: &str) -> Result<Option<FromWorker>> {
    let mut line = String::new();
    loop {
        let reply = ask(
            host,
            "coder.recv",
            json!({ "job": job, "offset": line.len(), "wait_ms": 5000 }),
        )
        .await?;
        match reply["state"].as_str() {
            Some("idle") if line.is_empty() => return Ok(None),
            Some("line") => {}
            Some("gone") => bail!("the coder on that computer stopped without saying why"),
            _ => bail!("the computer sent a reply HQ does not understand"),
        }
        line.push_str(reply["piece"].as_str().context("a line with no piece")?);
        if line.len() > MAX_LINE {
            bail!("the computer sent more than HQ reads in one line");
        }
        if reply["more"] != json!(true) {
            return Ok(Some(
                serde_json::from_str(&line).context("the computer sent a line HQ cannot read")?,
            ));
        }
    }
}

pub struct Hub {
    pub db: Arc<Database>,
    pub provider: Arc<dyn LlmProvider>,
    pub model: String,
    pub caps: Caps,
}

impl Hub {
    fn count(&self, tokens: i64) -> Result<i64> {
        self.db
            .with_conn(move |c| hq_db::edge_sessions::count_computer_tokens(c, tokens))
    }

    fn stop_asked(&self, session: &str) -> bool {
        let id = session.to_string();
        self.db
            .with_conn(move |c| hq_db::edge_sessions::get(c, &id))
            .ok()
            .flatten()
            .is_some_and(|row| row.stop_requested)
    }

    /// One model call for the computer. An `Err` ends the run.
    async fn answer(&self, request: WireRequest, spent: &mut Spent) -> Result<WireReply> {
        if spent.calls >= self.caps.calls
            || spent.tokens_in + spent.tokens_out >= self.caps.run_tokens
        {
            bail!("this run reached its limit of model calls or tokens");
        }
        if self.count(0)? >= self.caps.day_tokens {
            bail!("coder runs on other computers reached today's token limit");
        }
        spent.calls += 1;
        let request = request.into_chat(&self.model);
        let reply = match self.provider.chat(&request).await {
            Ok(reply) => reply,
            Err(e) => {
                let message = format!("{e:#}");
                return Err(match classify_unavailable(&message) {
                    Some(kind) => ModelUnavailable {
                        model: self.model.clone(),
                        kind,
                        message,
                    }
                    .into(),
                    None => anyhow!("the model call failed: {message}"),
                });
            }
        };
        let usage = hq_llm::cost::Usage {
            input: reply.input_tokens,
            output: reply.output_tokens,
            cache_read: reply.cache_read_tokens,
            cache_write: reply.cache_write_tokens,
            reasoning: reply.reasoning_tokens,
            billed_usd: reply.provider_cost_usd,
        };
        let model = if reply.model.is_empty() {
            self.model.clone()
        } else {
            reply.model.clone()
        };
        spent.cost_usd += hq_llm::cost::price_call(
            hq_llm::cost::ProviderClass::of_name(self.provider.name()).for_session_budget(),
            &model,
            &usage,
        )
        .usd;
        spent.tokens_in += i64::from(reply.input_tokens);
        spent.tokens_out += i64::from(reply.output_tokens);
        spent.model = model;
        self.count(i64::from(reply.input_tokens) + i64::from(reply.output_tokens))?;
        Ok(reply.into())
    }

    /// Runs `run` on `computer` through `host` and leaves HQ's checkout holding the result.
    pub async fn run(
        &self,
        host: Host,
        computer: &OnComputer,
        run: &CoderRun,
        brief: String,
        timeout: Duration,
    ) -> Result<CoderDone> {
        let id = format!(
            "{}-{}-{}",
            run.session_id,
            run.attempt,
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );
        let opened = ask(
            &host,
            "coder.open",
            json!({ "job": id, "repo": computer.folder, "commit": computer.commit }),
        )
        .await
        .with_context(|| format!("could not start HQ's coder on {}", computer.host))?;
        let job = Job {
            host: host.clone(),
            id: id.clone(),
        };
        let tree = opened["path"]
            .as_str()
            .context("the computer named no folder")?;
        send(
            &host,
            &job.id,
            &ToWorker::Init {
                id: format!("edge-{id}"),
                task: run.goal.clone(),
                brief: format!("{brief}\nThe folder is {tree}.\n"),
                changes: computer.changes.clone(),
                timeout_secs: timeout.as_secs(),
            },
        )
        .await?;
        let deadline = Instant::now() + timeout;
        let mut spent = Spent::default();
        loop {
            if self.stop_asked(&run.session_id) {
                bail!("stopped by the owner");
            }
            if Instant::now() > deadline {
                bail!("the coder on {} ran out of time", computer.host);
            }
            match receive(&host, &job.id).await? {
                None => {}
                Some(FromWorker::Tool { name, arguments }) => {
                    logs::append_tool_call(&run.session_id, &name, &arguments);
                }
                Some(FromWorker::Model { id, request }) => {
                    match self.answer(request, &mut spent).await {
                        Ok(reply) => {
                            let reply = Box::new(reply);
                            send(&host, &job.id, &ToWorker::Reply { id, reply }).await?;
                        }
                        Err(e) => {
                            let message = e.to_string();
                            logs::append(&run.session_id, &format!("coder error: {message}"));
                            return Err(e);
                        }
                    }
                }
                Some(FromWorker::Failed { message }) => bail!("{message}"),
                Some(FromWorker::Done {
                    summary,
                    changes,
                    skipped,
                }) => {
                    snapshot::apply_from_outside(&run.checkout, &changes)?;
                    let mut summary = summary;
                    if !skipped.is_empty() {
                        summary.push_str(&format!(
                            "\nNot brought back from {}, as they are not text or are too large: {}",
                            computer.host,
                            skipped.join(", ")
                        ));
                    }
                    return Ok(CoderDone {
                        summary,
                        model: spent.model,
                        tokens_in: spent.tokens_in,
                        tokens_out: spent.tokens_out,
                        cost_usd: spent.cost_usd,
                    });
                }
            }
        }
    }
}
