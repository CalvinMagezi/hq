//! `hq_advise`: the main agent asks a model from another family to find what it missed.
//!
//! The call is stateless. The advisor gets one briefing (question, context, the agent's own take),
//! no tools and no transcript, and answers in a fixed JSON shape. Every limit is enforced here, in
//! code: a cap on calls per turn, a cap on input size, an optional allowlist of backends, and an
//! optional daily dollar budget. Secrets are redacted from the briefing before it leaves, and
//! nothing is sent once the session has read untrusted content (the session attests that; the
//! model cannot). Calls are filed in the ledger under origin `advisor`.

mod briefing;
mod events;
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
use hq_core::redact::redact_secrets;
use hq_db::Database;
use hq_db::usage_ledger::{period_bounds, scope_spend};
use hq_llm::budget::estimate_cost;
use hq_llm::cost::{CostSource, ProviderClass, Usage, price_call};
use serde_json::{Value, json};

use briefing::{Briefing, Depth, Lens};
use events::Report;
pub use events::observed;
use reply::{Advice, clip};
use select::{Active, Candidate, plan};

use crate::tasks::verify::reviewer::family_of;

use crate::provenance::{NATIVE_BACKEND_ARG, NATIVE_MODEL_ARG, NATIVE_RUN_ARG, NATIVE_TAINTED_ARG};
use hq_tool_api::registry::HqTool;

struct PublishOutside;

#[async_trait]
impl crate::harness_session::pre_pr_review::Outside for PublishOutside {
    async fn advise(
        &self,
        db: Arc<Database>,
        cfg: &HqConfig,
        run: &str,
        avoid_family: &str,
        briefing: (&str, &str, &str),
    ) -> Result<Value> {
        advise_once(db, cfg, run, avoid_family, briefing).await
    }

    fn lane_family(&self, lane: &str, cfg: &HqConfig) -> String {
        use crate::tasks::verify::helper_reviewer::{COPILOT_FAMILY, session_lane_family};
        // A Copilot lane with no model set runs whatever Copilot picks: no family to count on.
        match session_lane_family(lane, cfg) {
            f if f == COPILOT_FAMILY => {
                crate::harness_session::pre_pr_review::UNKNOWN_FAMILY.into()
            }
            f => f,
        }
    }

    fn model_family(&self, model: &str) -> String {
        family_of(model)
    }
}

/// Lets the pre-PR review in `harness_session_publish` ask the advisor. Call once at start-up.
pub fn install_for_publish() {
    crate::harness_session::pre_pr_review::install_outside(Arc::new(PublishOutside));
}

pub const TOOL_NAME: &str = "hq_advise";
/// Turns whose call counts are remembered; the oldest is forgotten first.
const TURNS_REMEMBERED: usize = 256;
/// How long a backend that failed is left alone.
const COOLDOWN: Duration = Duration::from_secs(300);

pub fn create_advisor_tools(db: Arc<Database>, config: &HqConfig) -> Vec<Box<dyn HqTool>> {
    if !config.advisor.enabled {
        return Vec::new();
    }
    if config.advisor.max_input_chars < hq_core::config::ADVISOR_MIN_INPUT_CHARS {
        tracing::warn!(
            configured = config.advisor.max_input_chars,
            used = hq_core::config::ADVISOR_MIN_INPUT_CHARS,
            "advisor.max_input_chars is below the minimum; the minimum is used"
        );
    }
    vec![Box::new(AdvisorTool::new(
        db,
        config.advisor.clone(),
        Candidates::Config(Box::new(config.clone()), OnceLock::new()),
    ))]
}

/// One advisor call made by HQ itself, not by a model's tool call: the pre-PR review of a small
/// change. HQ writes the briefing, so the session counts as clean; `avoid_family` names the
/// author's family so the answer comes from another one. Declined when `advisor.enabled` is off.
pub async fn advise_once(
    db: Arc<Database>,
    config: &HqConfig,
    run: &str,
    avoid_family: &str,
    briefing: (&str, &str, &str),
) -> Result<Value> {
    if !config.advisor.enabled {
        return Ok(json!({ "status": "declined", "reason": "advisor.enabled is off" }));
    }
    let tool = AdvisorTool::new(
        db,
        config.advisor.clone(),
        Candidates::Config(Box::new(config.clone()), OnceLock::new()),
    );
    let (question, context, my_take) = briefing;
    let args = json!({
        "question": question,
        "context": context,
        "my_take": my_take,
        "lens": "adversarial",
        "depth": "quick",
        NATIVE_RUN_ARG: run,
        NATIVE_TAINTED_ARG: false,
        NATIVE_MODEL_ARG: avoid_family,
    });
    tool.execute(args).await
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
    /// What this process has spent or has in flight today, which the ledger may not show yet.
    spend: Mutex<Spend>,
}

/// Dollars of today's cap that the usage ledger can lag behind on. A call's cost is written to the
/// ledger some time after it returns, so two calls close together would both read the old total.
#[derive(Default)]
struct Spend {
    /// Start of the UTC day this describes; a new day starts it afresh.
    day: i64,
    /// The ledger's total the first time it was read today, before any call of this process.
    base: Option<f64>,
    /// Dollars this process's finished calls cost today.
    local: f64,
    /// Worst-case dollars of calls started and not finished.
    in_flight: f64,
}

impl AdvisorTool {
    fn new(db: Arc<Database>, config: AdvisorConfig, candidates: Candidates) -> Self {
        Self {
            db,
            config,
            candidates,
            turns: Mutex::new(Vec::new()),
            failed: Mutex::new(HashMap::new()),
            spend: Mutex::new(Spend::default()),
        }
    }

    fn turn_cap_reached(&self, used: u8) -> Option<String> {
        let cap = self.config.max_calls_per_turn;
        (used >= cap).then(|| {
            format!(
                "{TOOL_NAME} is limited to {cap} call{} per turn (advisor.max_calls_per_turn) and this turn has used {used}. Decide with what you have, or finish the turn and ask again in the next one.",
                if cap == 1 { "" } else { "s" },
            )
        })
    }

    /// Why `run`'s turn may not call the advisor again, if it may not. Counts nothing.
    fn check_turn_slot(&self, run: &str) -> Option<String> {
        let turns = self.turns.lock().unwrap_or_else(|e| e.into_inner());
        let used = turns.iter().find(|(r, _)| r == run).map_or(0, |(_, n)| *n);
        self.turn_cap_reached(used)
    }

    /// Count one call in `run`'s turn, or say why it may not be made. Taken only when a call is
    /// about to reach a model, so a call that is declined first does not use up the turn's quota.
    fn take_turn_slot(&self, run: &str) -> std::result::Result<(), String> {
        let mut turns = self.turns.lock().unwrap_or_else(|e| e.into_inner());
        let used = turns.iter().find(|(r, _)| r == run).map_or(0, |(_, n)| *n);
        if let Some(reason) = self.turn_cap_reached(used) {
            return Err(reason);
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

    /// Dollars counted against today's cap, with `spend` brought to today: the ledger's total, or
    /// what this process knows it spent on top of the ledger's first reading, whichever is more.
    /// `None` when the ledger cannot be read.
    fn committed(&self, spend: &mut Spend) -> Option<f64> {
        let (since, until) = period_bounds(BudgetPeriod::Day, chrono::Utc::now().timestamp());
        if spend.day != since {
            *spend = Spend {
                day: since,
                ..Spend::default()
            };
        }
        let scope = BudgetScope::Origin(hq_llm::origin::ADVISOR.to_string());
        let ledger = self
            .db
            .with_conn(|conn| scope_spend(conn, &scope, since, until))
            .ok()?;
        let base = *spend.base.get_or_insert(ledger);
        Some(ledger.max(base + spend.local))
    }

    /// Whether `limit` is already used up, counting calls in flight. A ledger that cannot be read
    /// counts as spent: the cap fails closed.
    fn budget_spent(&self, limit: f64) -> bool {
        let mut spend = self.spend.lock().unwrap_or_else(|e| e.into_inner());
        self.committed(&mut spend)
            .is_none_or(|done| done + spend.in_flight >= limit)
    }

    /// Set `estimate` dollars aside for a call about to start, if the cap still has room for it.
    fn reserve(&self, estimate: f64, limit: f64) -> bool {
        let mut spend = self.spend.lock().unwrap_or_else(|e| e.into_inner());
        let Some(done) = self.committed(&mut spend) else {
            return false;
        };
        if done + spend.in_flight + estimate > limit {
            return false;
        }
        spend.in_flight += estimate;
        true
    }

    /// Replace a reservation with what the call really cost.
    fn settle(&self, reserved: f64, actual: f64) {
        let mut spend = self.spend.lock().unwrap_or_else(|e| e.into_inner());
        spend.in_flight = (spend.in_flight - reserved).max(0.0);
        let (since, _) = period_bounds(BudgetPeriod::Day, chrono::Utc::now().timestamp());
        if spend.day == since {
            spend.local += actual;
        }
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
        let lens = args.get("lens").and_then(Value::as_str);
        let mut report = Report::new(
            lens.and_then(Lens::parse)
                .unwrap_or(Lens::Adversarial)
                .as_str(),
        );
        let result = self.advise(args, &mut report).await;
        report.finish(&result);
        result
    }
}

impl AdvisorTool {
    async fn advise(&self, args: Value, report: &mut Report) -> Result<Value> {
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
        // Only the session's own word that it is clean counts; a missing flag is a tainted one.
        if args.get(NATIVE_TAINTED_ARG).and_then(Value::as_bool) != Some(false) {
            return Ok(refused(format!(
                "this session has read content an outsider could have written, so {TOOL_NAME} will not send anything to another model. Carry on without it, or ask again in a new session."
            )));
        }
        if let Some(reason) = self.check_turn_slot(run) {
            return Ok(refused(reason));
        }

        let candidates = self.candidates.all();
        let active = Active::resolve(
            text_arg(&args, NATIVE_BACKEND_ARG),
            text_arg(&args, NATIVE_MODEL_ARG),
            candidates,
        );

        let budget = self.config.daily_budget_usd;
        let over_budget = budget.is_some_and(|limit| self.budget_spent(limit));
        let allowed = |c: &Candidate| {
            self.config.allowed_backends.is_empty()
                || self
                    .config
                    .allowed_backends
                    .iter()
                    .any(|name| name.trim().eq_ignore_ascii_case(&c.backend))
        };
        let picks = plan(
            candidates,
            &active,
            depth == Depth::Deep,
            over_budget,
            &|c| allowed(c) && !self.cooling(&c.backend),
        );
        if picks.is_empty() {
            let reason = if over_budget {
                format!(
                    "the advisor's daily budget (advisor.daily_budget_usd = {:.2}) is spent and no free backend is configured",
                    budget.unwrap_or_default()
                )
            } else {
                "no backend is available to ask: none other than the current one is configured, allowed (advisor.allowed_backends) and healthy".to_string()
            };
            return Ok(json!({ "status": "declined", "reason": reason }));
        }

        // Secrets never leave, whatever the model pasted into the briefing.
        let question = redact_secrets(question);
        let context = redact_secrets(text_arg(&args, "context"));
        let my_take = redact_secrets(text_arg(&args, "my_take"));
        let redacted = question != text_arg(&args, "question")
            || context != text_arg(&args, "context")
            || my_take != text_arg(&args, "my_take");
        let briefing =
            Briefing::bounded(&question, &context, &my_take, self.config.max_input_chars);
        let timeout = match depth {
            Depth::Quick => Duration::from_secs(45),
            Depth::Deep => Duration::from_secs(90),
        };

        let mut tried = Vec::new();
        let mut budget_skips = Vec::new();
        let mut slot_taken = false;
        for pick in picks {
            let c = pick.candidate;
            let request = briefing::request(&c.model, lens, depth, &briefing);
            let class = if c.free {
                ProviderClass::Flat
            } else {
                ProviderClass::Metered
            };
            // Under a cap, a call is made only if its worst-case price fits in what is left, and
            // that price is held back until the call ends so a second call cannot spend it too.
            let mut reserved = 0.0;
            if let Some(limit) = budget.filter(|_| !c.free) {
                match estimate_cost(class, &request) {
                    None => {
                        budget_skips.push(format!("{} has no known price", c.backend));
                        continue;
                    }
                    Some(estimate) if self.reserve(estimate, limit) => reserved = estimate,
                    Some(_) => {
                        budget_skips.push(format!("{} would pass the budget", c.backend));
                        continue;
                    }
                }
            }
            if !slot_taken {
                if let Err(reason) = self.take_turn_slot(run) {
                    self.settle(reserved, 0.0);
                    return Ok(refused(reason));
                }
                slot_taken = true;
            }
            report.start(&c.model);
            let started = Instant::now();
            let call = hq_llm::with_origin(hq_llm::origin::ADVISOR, c.provider.chat(&request));
            match tokio::time::timeout(timeout, call).await {
                Ok(Ok(response)) => {
                    let priced = price_call(
                        class,
                        &c.model,
                        &Usage {
                            input: response.input_tokens,
                            output: response.output_tokens,
                            cache_read: response.cache_read_tokens,
                            cache_write: response.cache_write_tokens,
                            reasoning: response.reasoning_tokens,
                            billed_usd: response.provider_cost_usd,
                        },
                    );
                    // A price that cannot be worked out is charged at its worst case.
                    let cost = if priced.source == CostSource::Unpriced {
                        reserved
                    } else {
                        priced.usd
                    };
                    self.settle(reserved, cost);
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
                        "secrets_redacted": redacted,
                        "latency_ms": started.elapsed().as_millis() as u64,
                        "tokens_in": response.input_tokens,
                        "tokens_out": response.output_tokens,
                        "cost_usd": cost,
                    });
                    if let (Some(out), Some(meta)) = (out.as_object_mut(), meta.as_object()) {
                        out.extend(meta.clone());
                    }
                    return Ok(out);
                }
                Ok(Err(e)) => {
                    self.settle(reserved, 0.0);
                    tracing::warn!(backend = %c.backend, error = %e, "advisor call failed");
                    tried.push(c.backend.clone());
                    self.note_failure(&c.backend);
                }
                Err(_) => {
                    // A call that ran out of time may still be billed, so it keeps its reservation's price.
                    self.settle(reserved, reserved);
                    tracing::warn!(backend = %c.backend, "advisor call timed out");
                    tried.push(c.backend.clone());
                    self.note_failure(&c.backend);
                }
            }
        }
        if tried.is_empty() {
            return Ok(json!({
                "status": "declined",
                "reason": format!(
                    "the advisor's daily budget (advisor.daily_budget_usd = {:.2}) leaves no room: {}",
                    budget.unwrap_or_default(),
                    budget_skips.join(", ")
                ),
            }));
        }
        Ok(json!({
            "status": "unavailable",
            "reason": "every backend tried failed or timed out; carry on without the advisor",
            "tried": tried,
        }))
    }
}
