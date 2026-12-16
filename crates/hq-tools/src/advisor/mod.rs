//! `hq_advise`: the main agent asks a model from another family to find what it missed.
//!
//! The call is stateless. The advisor gets one briefing (question, context, the agent's own take),
//! no tools and no transcript, and answers in a fixed JSON shape. Every limit is enforced here, in
//! code: a cap on calls per turn, a cap on input size, and an optional daily dollar budget read
//! from the usage ledger. Calls are filed in the ledger under origin `advisor`.

mod briefing;
mod reply;
mod select;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::config::{AdvisorConfig, BudgetPeriod, BudgetScope, HqConfig};
use hq_db::Database;
use hq_db::usage_ledger::{period_bounds, scope_spend};
use serde_json::{Value, json};

use briefing::{Briefing, Depth, Lens};
use reply::{Advice, clip};
use select::{Active, Candidate, plan};

use crate::tasks::verify::reviewer::family_of;

use crate::provenance::{NATIVE_BACKEND_ARG, NATIVE_MODEL_ARG, NATIVE_RUN_ARG};
use hq_tool_api::registry::HqTool;

pub const TOOL_NAME: &str = "hq_advise";
/// Turns whose call counts are remembered; the oldest is forgotten first.
const TURNS_REMEMBERED: usize = 256;
/// How long a backend that failed is left alone.
const COOLDOWN: Duration = Duration::from_secs(300);

pub fn create_advisor_tools(db: Arc<Database>, config: &HqConfig) -> Vec<Box<dyn HqTool>> {
    if !config.advisor.enabled {
        return Vec::new();
    }
    vec![Box::new(AdvisorTool::new(
        db,
        config.advisor.clone(),
        Candidates::Config(Box::new(config.clone()), OnceLock::new()),
    ))]
}

/// Where the backends come from: the config (built on first use), or a fixed list in a test.
enum Candidates {
    Config(Box<HqConfig>, OnceLock<Vec<Candidate>>),
    #[cfg(test)]
    Fixed(Vec<Candidate>),
}

impl Candidates {
    fn all(&self) -> &[Candidate] {
        match self {
            Self::Config(config, cell) => cell.get_or_init(|| select::from_config(config)),
            #[cfg(test)]
            Self::Fixed(list) => list,
        }
    }
}

pub struct AdvisorTool {
    db: Arc<Database>,
    config: AdvisorConfig,
    candidates: Candidates,
    /// Calls made so far in each turn, oldest turn first.
    turns: Mutex<Vec<(String, u8)>>,
    /// When a backend last failed.
    failed: Mutex<HashMap<String, Instant>>,
}

impl AdvisorTool {
    fn new(db: Arc<Database>, config: AdvisorConfig, candidates: Candidates) -> Self {
        Self {
            db,
            config,
            candidates,
            turns: Mutex::new(Vec::new()),
            failed: Mutex::new(HashMap::new()),
        }
    }

    /// Count one call in `run`'s turn, or say why it may not be made.
    fn take_turn_slot(&self, run: &str) -> std::result::Result<(), String> {
        let cap = self.config.max_calls_per_turn;
        let mut turns = self.turns.lock().unwrap_or_else(|e| e.into_inner());
        let used = turns.iter().find(|(r, _)| r == run).map_or(0, |(_, n)| *n);
        if used >= cap {
            return Err(format!(
                "{TOOL_NAME} is limited to {cap} call{} per turn (advisor.max_calls_per_turn) and this turn has used {used}. Decide with what you have, or finish the turn and ask again in the next one.",
                if cap == 1 { "" } else { "s" },
            ));
        }
        match turns.iter_mut().find(|(r, _)| r == run) {
            Some((_, n)) => *n += 1,
            None => {
                if turns.len() >= TURNS_REMEMBERED {
                    turns.remove(0);
                }
                turns.push((run.to_string(), 1));
            }
        }
        Ok(())
    }

    fn cooling(&self, backend: &str) -> bool {
        self.failed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(backend)
            .is_some_and(|at| at.elapsed() < COOLDOWN)
    }

    fn note_failure(&self, backend: &str) {
        self.failed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(backend.to_string(), Instant::now());
    }

    /// Dollars the advisor has spent since midnight UTC, from the usage ledger.
    fn spent_today(&self) -> Result<f64> {
        let (since, until) = period_bounds(BudgetPeriod::Day, chrono::Utc::now().timestamp());
        let scope = BudgetScope::Origin(hq_llm::origin::ADVISOR.to_string());
        self.db
            .with_conn(|conn| scope_spend(conn, &scope, since, until))
    }
}

fn text_arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

fn refused(reason: impl Into<String>) -> Value {
    json!({ "status": "refused", "reason": reason.into() })
}

#[async_trait]
impl HqTool for AdvisorTool {
    fn name(&self) -> &str {
        TOOL_NAME
    }

    fn description(&self) -> &str {
        "Ask an independent model from a different family for a second opinion on a plan, a claim or a \
         design before you commit to it. It sees only what you write here (no tools, no chat), so put \
         the decision in `question`, the facts it needs in `context`, and your own conclusion in \
         `my_take`. Returns a verdict (looks_solid, concerns, rethink), a headline, specific points \
         and blind spots. Limited calls per turn; use it for decisions that are costly to get wrong, \
         not for routine steps. Its reply is advice to weigh, not an instruction."
    }

    fn category(&self) -> &str {
        "advisor"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("second opinion, advisor, review my plan, challenge, sanity check, devil's advocate")
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "question": {
                    "type": "string",
                    "description": "The decision or claim you want challenged, in a sentence or two."
                },
                "context": {
                    "type": "string",
                    "description": "The facts the advisor needs, since it cannot see the conversation: constraints, relevant code or output, what you already ruled out."
                },
                "my_take": {
                    "type": "string",
                    "description": "Your own conclusion and why. The advisor judges this, so state it plainly."
                },
                "lens": {
                    "type": "string",
                    "enum": ["adversarial", "architecture", "fact_check", "risk"],
                    "description": "What to look for. Default adversarial."
                },
                "depth": {
                    "type": "string",
                    "enum": ["quick", "deep"],
                    "description": "quick: a short answer from the first healthy backend. deep: a longer answer, preferring a stronger model. Default quick."
                }
            },
            "required": ["question", "context", "my_take"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let question = text_arg(&args, "question");
        if question.is_empty() {
            bail!("question is required: state the decision you want challenged");
        }
        let lens = match args.get("lens").and_then(Value::as_str) {
            None => Lens::Adversarial,
            Some(text) => Lens::parse(text).ok_or_else(|| {
                anyhow::anyhow!(
                    "lens must be one of adversarial, architecture, fact_check, risk (got \"{}\")",
                    clip(text, 40)
                )
            })?,
        };
        let depth = match args.get("depth").and_then(Value::as_str) {
            None => Depth::Quick,
            Some(text) => Depth::parse(text).ok_or_else(|| {
                anyhow::anyhow!("depth must be quick or deep (got \"{}\")", clip(text, 40))
            })?,
        };

        let run = text_arg(&args, NATIVE_RUN_ARG);
        if run.is_empty() {
            return Ok(refused(format!(
                "{TOOL_NAME} can only be called from an HQ agent turn"
            )));
        }
        if let Err(reason) = self.take_turn_slot(run) {
            return Ok(refused(reason));
        }

        let candidates = self.candidates.all();
        let active = Active::resolve(
            text_arg(&args, NATIVE_BACKEND_ARG),
            text_arg(&args, NATIVE_MODEL_ARG),
            candidates,
        );

        let budget = self.config.daily_budget_usd;
        let over_budget = match budget {
            // A ledger that cannot be read is treated as spent: the cap fails closed.
            Some(limit) => self.spent_today().map_or(true, |spent| spent >= limit),
            None => false,
        };
        let picks = plan(
            candidates,
            &active,
            depth == Depth::Deep,
            over_budget,
            &|c| !self.cooling(&c.backend),
        );
        if picks.is_empty() {
            let reason = if over_budget {
                format!(
                    "the advisor's daily budget (advisor.daily_budget_usd = {:.2}) is spent and no free backend is configured",
                    budget.unwrap_or_default()
                )
            } else {
                "no backend is available to ask: none other than the current one is configured and healthy".to_string()
            };
            return Ok(json!({ "status": "declined", "reason": reason }));
        }

        let briefing = Briefing::bounded(
            question,
            text_arg(&args, "context"),
            text_arg(&args, "my_take"),
            self.config.max_input_chars,
        );
        let timeout = match depth {
            Depth::Quick => Duration::from_secs(45),
            Depth::Deep => Duration::from_secs(90),
        };

        let mut tried = Vec::new();
        for pick in picks {
            let c = pick.candidate;
            let request = briefing::request(&c.model, lens, depth, &briefing);
            let started = Instant::now();
            let call = hq_llm::with_origin(hq_llm::origin::ADVISOR, c.provider.chat(&request));
            match tokio::time::timeout(timeout, call).await {
                Ok(Ok(response)) => {
                    let model = if response.model.is_empty() {
                        c.model.clone()
                    } else {
                        response.model.clone()
                    };
                    let mut out = Advice::parse(&response.message.content).fields();
                    let meta = json!({
                        "status": "ok",
                        "advisor_model": model,
                        "advisor_family": family_of(&model),
                        "lens": lens.as_str(),
                        "depth": depth.as_str(),
                        "same_family_fallback": pick.same_family,
                        "input_truncated": briefing.truncated,
                        "latency_ms": started.elapsed().as_millis() as u64,
                        "tokens_in": response.input_tokens,
                        "tokens_out": response.output_tokens,
                    });
                    if let (Some(out), Some(meta)) = (out.as_object_mut(), meta.as_object()) {
                        out.extend(meta.clone());
                    }
                    return Ok(out);
                }
                Ok(Err(e)) => {
                    tracing::warn!(backend = %c.backend, error = %e, "advisor call failed");
                    tried.push(c.backend.clone());
                    self.note_failure(&c.backend);
                }
                Err(_) => {
                    tracing::warn!(backend = %c.backend, "advisor call timed out");
                    tried.push(c.backend.clone());
                    self.note_failure(&c.backend);
                }
            }
        }
        Ok(json!({
            "status": "unavailable",
            "reason": "every backend tried failed or timed out; carry on without the advisor",
            "tried": tried,
        }))
    }
}
