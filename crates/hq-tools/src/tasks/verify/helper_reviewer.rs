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

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use hq_core::config::HqConfig;
use hq_db::Database;

use super::reviewer::{ReviewReply, ReviewRequest, Reviewer, SYSTEM_PROMPT, build_prompt};
use crate::harness_session::choose::Lane;
use crate::harness_session::review_run::{self, Ran};

/// What the helper is told after the task and the evidence.
const HELPER_RULES: &str = "\n\nYou are a reviewer, started by HQ for this one review. You have no \
files to inspect and nothing to change: do not edit, create or delete anything, do not publish, \
push or merge, and do not run commands. Give your verdict once, by calling the HQ tool \
`report_review` (through `hq_call`) with the JSON object described above as its arguments, then \
end your turn.";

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
    why_none: Option<String>,
    timeout: Duration,
    runner: Arc<dyn Runner>,
}

impl HelperReviewer {
    /// The reviewer for one pass, on the lanes that can take a review now.
    pub async fn start(db: Arc<Database>, cfg: &HqConfig, timeout: Duration) -> Self {
        let lanes = review_run::review_lanes(&db, cfg).await;
        Self::new(lanes, Arc::new(SessionRunner(db)), timeout)
    }

    pub fn new(lanes: Result<Vec<Lane>>, runner: Arc<dyn Runner>, timeout: Duration) -> Self {
        let (usable, why_none) = match lanes {
            Err(e) => (Vec::new(), Some(format!("{e:#}"))),
            Ok(lanes) => {
                let skipped: Vec<String> = lanes
                    .iter()
                    .filter_map(|l| l.unusable.as_ref().map(|w| format!("{} ({w})", l.name)))
                    .collect();
                let usable: Vec<String> = lanes
                    .iter()
                    .filter(|l| l.unusable.is_none())
                    .map(|l| l.name.clone())
                    .collect();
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
            why_none,
            timeout,
            runner,
        }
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

    fn unavailable(&self) -> Option<String> {
        self.why_none.clone()
    }

    fn waits_on_lanes(&self) -> bool {
        true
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
        }
    }

    pub fn shut(name: &str, why: &str) -> Lane {
        Lane {
            name: name.to_string(),
            running: 0,
            unusable: Some(why.to_string()),
        }
    }
}
