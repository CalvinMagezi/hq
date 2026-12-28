//! The reviewer that is a helper session on a coding-agent lane, not a model priced in USD
//! (`tasks.verification.reviewer_helpers`, docs/TASK_VERIFICATION.md, "Reviews by a helper").
//!
//! The lanes are the owner's routing for review work with every lane that cannot take one left
//! out (quota line, live cap, not installed, no HQ tools connected), so a lane over its limit is
//! skipped. Each lane stands in for a "model": the pipeline asks them in order, prefers one that
//! did not do the work, and counts families, so a tier 2 task needs two lanes of different
//! families. The session itself, its read-only policy and its identity-bound verdict are in
//! `harness_session::review_run`; the evidence in the prompt is fenced as data like any review.
//! With no lane the task waits and says why; nothing here passes a task.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use hq_core::config::{BackendKind, HqConfig};
use hq_db::Database;

use super::reviewer::{
    ReviewReply, ReviewRequest, Reviewer, SYSTEM_PROMPT, build_prompt, family_of,
};
use crate::harness_session::choose::{self, Lane};
use crate::harness_session::review_run::{self, Ran};

/// What the helper is told after the task and the evidence.
const HELPER_RULES: &str = "\n\nYou are a reviewer, started by HQ for this one review. You have no \
files to inspect and nothing to change: do not edit, create or delete anything, do not publish, \
push or merge, and do not run commands. Give your verdict once, by calling the HQ tool \
`report_review` (through `hq_call`) with the JSON object described above as its arguments, then \
end your turn.";

/// Longest one helper review may run. A task may start at most two (see `time_budget`), so it
/// holds the pass for at most three of these, well inside the pass deadline.
pub const HELPER_REVIEW_TIMEOUT: Duration = Duration::from_secs(300);

/// The family of a lane: what the owner declared, else the one behind the agents HQ knows, else
/// one shared "unknown" family, so two lanes of unknown models are never two opinions.
pub fn lane_family(lane: &str, declared: &BTreeMap<String, String>) -> String {
    lane_family_with(lane, declared, &|_| None)
}

/// Lane names whose agent runs whatever model GitHub Copilot is set to, so their family is that
/// model's, never a guess.
const COPILOT_LANES: [&str; 4] = ["github-copilot", "copilot", "copilot-lean", "copilot-cli"];
/// The family of a Copilot lane when no model is configured anywhere: its own, so it is never
/// mistaken for "unknown" and never counted as the author's family by accident.
pub const COPILOT_FAMILY: &str = "github-copilot";

/// [`lane_family`] with the configuration behind it: a profile's model and the model of the
/// Copilot backend decide the family of a lane the built-in table cannot.
pub fn lane_family_in(lane: &str, cfg: &HqConfig) -> String {
    let models = |name: &str| active_model(name, cfg, true);
    lane_family_with(
        lane,
        &cfg.tasks.verification.reviewer_lane_families,
        &models,
    )
}

/// The family of the model a review session on `lane` really starts on. A review spawns the
/// lane's own profile (no model override), so HQ's Copilot backend model, which only drives
/// HQ's chat, never decides it: a Copilot lane without a profile model stays [`COPILOT_FAMILY`].
pub fn session_lane_family(lane: &str, cfg: &HqConfig) -> String {
    let models = |name: &str| active_model(name, cfg, false);
    lane_family_with(
        lane,
        &cfg.tasks.verification.reviewer_lane_families,
        &models,
    )
}

/// The model a lane is set to start on: its own profile's, else (when `backend`, for Copilot) the
/// configured Copilot backend's.
fn active_model(lane: &str, cfg: &HqConfig, backend: bool) -> Option<String> {
    let name = hq_core::harness_alias::canonical_name(lane.trim());
    let set = |m: &Option<String>| {
        m.as_ref()
            .filter(|m| {
                !matches!(
                    m.trim().to_ascii_lowercase().as_str(),
                    "" | "auto" | "default"
                )
            })
            .cloned()
    };
    if let Some(m) = cfg
        .agent_host
        .harness_profiles
        .get(name)
        .and_then(|p| set(&p.model))
    {
        return Some(m);
    }
    if !backend || !COPILOT_LANES.contains(&name) {
        return None;
    }
    cfg.backends
        .backends
        .iter()
        .filter(|b| {
            b.enabled
                && matches!(
                    b.kind,
                    BackendKind::GithubCopilotCli | BackendKind::GithubCopilotApi
                )
        })
        .find_map(|b| set(&b.model))
}

fn lane_family_with(
    lane: &str,
    declared: &BTreeMap<String, String>,
    active_model: &dyn Fn(&str) -> Option<String>,
) -> String {
    let name = hq_core::harness_alias::canonical_name(lane.trim());
    if let Some(f) = declared.get(name).filter(|f| !f.trim().is_empty()) {
        return family_of(f);
    }
    if let Some(model) = active_model(name) {
        let family = family_of(&model);
        if family != "unknown" {
            return family;
        }
    }
    match name {
        "claude-code" | "claude-total" => "anthropic",
        "codex" => "openai",
        "antigravity" => "google",
        n if COPILOT_LANES.contains(&n) => COPILOT_FAMILY,
        _ => "unknown",
    }
    .to_string()
}

/// Starts a review and brings back its verdict. The real one runs a session; tests script one.
#[async_trait]
pub trait Runner: Send + Sync {
    async fn run(&self, lane: &str, prompt: &str, timeout: Duration) -> Result<Ran>;
}

struct SessionRunner(Arc<Database>);

#[async_trait]
impl Runner for SessionRunner {
    async fn run(&self, lane: &str, prompt: &str, timeout: Duration) -> Result<Ran> {
        review_run::run(&self.0, lane, prompt, timeout).await
    }
}

pub struct HelperReviewer {
    lanes: Vec<String>,
    /// Lanes that are set up: the usable ones and those only out of quota for now.
    pool: Vec<String>,
    why_none: Option<String>,
    timeout: Duration,
    runner: Arc<dyn Runner>,
    declared: BTreeMap<String, String>,
    /// Families resolved against the configuration (a profile's model, Copilot's backend).
    resolved: BTreeMap<String, String>,
}

impl HelperReviewer {
    /// The reviewer for one pass, on the lanes that can take a review now.
    ///
    /// Review sessions an earlier pass left running (a daemon that restarted mid-review) are
    /// stopped first: nothing of this pass's own exists yet.
    pub async fn start(db: Arc<Database>, cfg: &HqConfig) -> Self {
        review_run::stop_stale(&db).await;
        let lanes = review_run::review_lanes(&db, cfg).await;
        let mut me = Self::new(lanes, Arc::new(SessionRunner(db)), HELPER_REVIEW_TIMEOUT);
        me.declared = cfg.tasks.verification.reviewer_lane_families.clone();
        me.resolved = me
            .pool
            .iter()
            .map(|l| (l.clone(), lane_family_in(l, cfg)))
            .collect();
        me
    }

    pub fn new(lanes: Result<Vec<Lane>>, runner: Arc<dyn Runner>, timeout: Duration) -> Self {
        let mut pool: Vec<String> = Vec::new();
        let (usable, why_none) = match lanes {
            Err(e) => (Vec::new(), Some(format!("{e:#}"))),
            Ok(lanes) => {
                pool = lanes
                    .iter()
                    .filter(|l| {
                        // A full or spent lane comes back on its own; anything else does not.
                        l.unusable
                            .as_ref()
                            .is_none_or(|w| w.contains("quota") || w.contains("live cap"))
                    })
                    .map(|l| l.name.clone())
                    .collect();
                let skipped: Vec<String> = lanes
                    .iter()
                    .filter_map(|l| l.unusable.as_ref().map(|w| format!("{} ({w})", l.name)))
                    .collect();
                let mut open: Vec<&Lane> = lanes.iter().filter(|l| l.unusable.is_none()).collect();
                // As in `choose::pick`: the lane with the most allowance left goes first, one HQ
                // has no reading for next, and one on course to run out of allowance last.
                open.sort_by_key(|l| choose::rank_key(l));
                let usable: Vec<String> = open.iter().map(|l| l.name.clone()).collect();
                let why_none = usable.is_empty().then(|| {
                    format!(
                        "no coding-agent lane can take a review now: {}",
                        if skipped.is_empty() {
                            "none is listed".to_string()
                        } else {
                            skipped.join(", ")
                        }
                    )
                });
                (usable, why_none)
            }
        };
        Self {
            lanes: usable,
            pool,
            why_none,
            timeout,
            runner,
            declared: BTreeMap::new(),
            resolved: BTreeMap::new(),
        }
    }

    pub fn with_families(mut self, declared: BTreeMap<String, String>) -> Self {
        self.declared = declared;
        self
    }
}

#[async_trait]
impl Reviewer for HelperReviewer {
    fn models(&self) -> Vec<String> {
        self.lanes.clone()
    }

    async fn review(&self, request: &ReviewRequest) -> Result<ReviewReply> {
        let prompt = format!("{SYSTEM_PROMPT}\n\n{}{HELPER_RULES}", build_prompt(request));
        let ran = self
            .runner
            .run(&request.model, &prompt, self.timeout)
            .await?;
        Ok(ReviewReply {
            text: ran.verdict,
            model: ran.harness,
        })
    }

    fn lane_pool(&self) -> Vec<String> {
        self.pool.clone()
    }

    fn unavailable(&self) -> Option<String> {
        self.why_none.clone()
    }

    fn waits_on_lanes(&self) -> bool {
        true
    }

    fn family(&self, model: &str) -> String {
        match self.resolved.get(model) {
            Some(family) => family.clone(),
            None => lane_family(model, &self.declared),
        }
    }

    fn time_budget(&self) -> Option<Duration> {
        Some(self.timeout * 2)
    }
}

#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use std::sync::Mutex;

    /// Answers per lane and remembers what it ran, with the prompt.
    pub struct ScriptedRunner {
        pub verdicts: Mutex<Vec<(String, Result<String>)>>,
        pub ran: Mutex<Vec<(String, String)>>,
    }

    impl ScriptedRunner {
        pub fn new(verdicts: Vec<(&str, Result<String>)>) -> Arc<Self> {
            Arc::new(Self {
                verdicts: Mutex::new(
                    verdicts
                        .into_iter()
                        .map(|(l, v)| (l.to_string(), v))
                        .collect(),
                ),
                ran: Mutex::new(Vec::new()),
            })
        }
        pub fn lanes_run(&self) -> Vec<String> {
            self.ran
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.0.clone())
                .collect()
        }
    }

    #[async_trait]
    impl Runner for ScriptedRunner {
        async fn run(&self, lane: &str, prompt: &str, _timeout: Duration) -> Result<Ran> {
            self.ran
                .lock()
                .unwrap()
                .push((lane.to_string(), prompt.to_string()));
            let mut all = self.verdicts.lock().unwrap();
            let at = all
                .iter()
                .position(|(l, _)| l == lane)
                .ok_or_else(|| anyhow::anyhow!("no scripted verdict for {lane}"))?;
            let (_, v) = all.remove(at);
            v.map(|verdict| Ran {
                harness: lane.to_string(),
                verdict,
            })
        }
    }

    pub fn open(name: &str) -> Lane {
        Lane {
            name: name.to_string(),
            running: 0,
            unusable: None,
            pressure: None,
            unreliable: None,
            silent: false,
            verified: false,
            remaining_pct: None,
            expiring_pct: None,
            stack_affinity: 0,
            review_score: 0,
            reserved: None,
            metered: false,
        }
    }

    pub fn shut(name: &str, why: &str) -> Lane {
        Lane {
            name: name.to_string(),
            running: 0,
            unusable: Some(why.to_string()),
            pressure: None,
            unreliable: None,
            silent: false,
            verified: false,
            remaining_pct: None,
            expiring_pct: None,
            stack_affinity: 0,
            review_score: 0,
            reserved: None,
            metered: false,
        }
    }
}

#[cfg(test)]
mod order_tests {
    use super::*;

    #[test]
    fn a_lane_running_out_of_allowance_reviews_last() {
        let pressed = Lane {
            pressure: Some("week at 40%, heading for 140%".into()),
            ..fake::open("claude-code")
        };
        let reviewer = HelperReviewer::new(
            Ok(vec![pressed, fake::open("antigravity")]),
            fake::ScriptedRunner::new(vec![]),
            HELPER_REVIEW_TIMEOUT,
        );
        assert_eq!(reviewer.models(), ["antigravity", "claude-code"]);
    }
}

#[cfg(test)]
mod family_tests {
    use super::*;

    #[test]
    fn claude_total_is_anthropic_and_copilot_is_never_unknown() {
        let none = BTreeMap::new();
        assert_eq!(lane_family("claude-total", &none), "anthropic");
        assert_eq!(lane_family("github-copilot", &none), COPILOT_FAMILY);
        assert_eq!(lane_family("copilot-lean", &none), COPILOT_FAMILY);
        assert_eq!(lane_family("cursor", &none), "unknown");
    }

    #[test]
    fn copilot_takes_the_family_of_the_model_it_is_set_to() {
        let mut cfg = HqConfig::default();
        assert_eq!(lane_family_in("github-copilot", &cfg), COPILOT_FAMILY);
        cfg.agent_host.harness_profiles =
            serde_yaml::from_str("copilot-lean:\n  base: github-copilot\n  model: gpt-6-luna\n")
                .unwrap();
        assert_eq!(lane_family_in("copilot-lean", &cfg), "openai");
        assert_eq!(lane_family_in("github-copilot", &cfg), COPILOT_FAMILY);
        let mut b: hq_core::config::BackendEntry = serde_yaml::from_str(
            "name: c\nkind: github-copilot-api\nmodel: claude-sonnet-5\nenabled: true\n",
        )
        .unwrap();
        b.enabled = true;
        cfg.backends.backends.push(b);
        assert_eq!(lane_family_in("github-copilot", &cfg), "anthropic");
    }

    #[test]
    fn a_review_session_ignores_the_copilot_backend_model() {
        let mut cfg = HqConfig::default();
        let mut b: hq_core::config::BackendEntry = serde_yaml::from_str(
            "name: c\nkind: github-copilot-api\nmodel: claude-sonnet-5\nenabled: true\n",
        )
        .unwrap();
        b.enabled = true;
        cfg.backends.backends.push(b);
        assert_eq!(lane_family_in("github-copilot", &cfg), "anthropic");
        assert_eq!(session_lane_family("github-copilot", &cfg), COPILOT_FAMILY);
        cfg.agent_host.harness_profiles =
            serde_yaml::from_str("copilot-lean:\n  base: github-copilot\n  model: gpt-6-luna\n")
                .unwrap();
        assert_eq!(session_lane_family("copilot-lean", &cfg), "openai");
    }

    #[test]
    fn a_declared_family_wins_over_everything() {
        let declared = BTreeMap::from([("claude-total".to_string(), "gpt-6".to_string())]);
        assert_eq!(lane_family("claude-total", &declared), "openai");
    }
}
