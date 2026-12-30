//! The state machine of a native `hq-edge` session, driven in Rust.
//!
//! `cloning -> editing -> publishing -> waiting_ci -> (diagnosing_ci -> fixing_ci -> publishing ->
//! waiting_ci)* -> ready_for_review | blocked`. Only `editing` and `fixing_ci` call a model, and
//! each calls it once, in one scoped loop that sees the checkout and nothing else. Cloning,
//! publishing, polling CI and reading the failing tail are plain function calls through [`Steps`].

use super::drift;
use super::phase::Phase;
use super::scope::{DiffStats, Scope};
use super::snapshot::{self, Baseline, FilePatch};
use anyhow::{Result, anyhow};
use async_trait::async_trait;
use hq_core::text::counted;
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// What CI says about a branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ci {
    Passed,
    Failed,
    /// The commit has no CI at all.
    None,
    Running,
}

/// One scoped coder run, either the first edit or a fix.
#[derive(Debug, Clone)]
pub struct CoderRun {
    pub session_id: String,
    pub checkout: PathBuf,
    pub goal: String,
    /// The failing step's own lines, for a fix. Nothing else of the log reaches the model.
    pub ci_tail: Option<String>,
    /// What the owner sent while the machine ran.
    pub steering: Vec<String>,
    /// What the checkout holds: the repository, the branch and the commit.
    pub source: String,
    /// The router's model to use; `None` lets the router decide.
    pub model: Option<String>,
    /// 0 for the first edit, 1.. for fixes.
    pub attempt: u32,
    /// The syntax gate's report when the last push was refused: the files, lines and columns the
    /// coder must repair before the push is tried again.
    pub syntax: Option<String>,
    /// The computer the coder runs on; `None` runs it here.
    pub computer: Option<OnComputer>,
}

/// A coder run sent to another computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnComputer {
    pub host: String,
    /// A checkout of the repository on that computer.
    pub folder: String,
    /// The commit `checkout` was made from.
    pub commit: String,
    /// What the session had already changed, for the computer to start from.
    pub changes: Vec<FilePatch>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CoderDone {
    pub summary: String,
    pub model: String,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub cost_usd: f64,
}

/// A model that refused the call for a reason another model would not share (sign-in refused, a
/// limit). The machine rests that model in `lane_health` and tries the next one.
#[derive(Debug)]
pub struct ModelUnavailable {
    pub model: String,
    pub kind: crate::harness_session::failover::Kind,
    pub message: String,
}

impl std::fmt::Display for ModelUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "model {} is unavailable: {}", self.model, self.message)
    }
}

impl std::error::Error for ModelUnavailable {}

/// `github_write` refused to push because a changed file does not parse. Nothing was pushed; the
/// machine hands `report` back to the coder instead of treating the session as failed.
#[derive(Debug)]
pub struct SyntaxRejected {
    pub report: String,
}

impl std::fmt::Display for SyntaxRejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "syntax check failed, nothing was pushed. Fix these and publish again:\n{}",
            self.report
        )
    }
}

impl std::error::Error for SyntaxRejected {}

/// The checkout holds no change. Typed, so the edge machine can report a run that only looked.
#[derive(Debug)]
pub struct NothingChanged {
    pub commit: String,
}

impl std::fmt::Display for NothingChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "nothing changed since commit {}", self.commit)
    }
}

impl std::error::Error for NothingChanged {}

/// What one publish did: the commit it added, and how much of the change the syntax gate parsed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pushed {
    /// `None` when the branch already held these changes.
    pub commit: Option<String>,
    pub parsed: u64,
    pub changed: u64,
}

pub struct Publish<'a> {
    pub workspace: &'a str,
    pub repo: &'a str,
    /// Without the `hq/` prefix.
    pub branch: &'a str,
    pub message: &'a str,
    pub title: &'a str,
    pub body: &'a str,
}

/// Everything the machine does that touches the world. The live implementation is `live::Live`;
/// the tests use a scripted one.
#[async_trait]
pub trait Steps: Send + Sync {
    async fn clone_repo(&self, workspace: &str, repo: &str, base: Option<&str>) -> Result<PathBuf>;
    /// The commit the last clone of `workspace` turned out to be, when the backend knows it.
    fn cloned_commit(&self, _workspace: &str) -> Option<String> {
        None
    }
    /// Bytes the last `clone_repo` for `workspace` pulled over the network (0 when it was served
    /// from a local cache). Shown as `bytes_transferred` on the session.
    async fn clone_bytes(&self, _workspace: &str) -> u64 {
        0
    }
    /// Puts the checkout on `branch` at `sha`, for a session that takes over work another helper
    /// pushed. Only called for a handover; a plain session never needs it.
    async fn resume_branch(
        &self,
        _checkout: &std::path::Path,
        _branch: &str,
        _sha: &str,
    ) -> Result<()> {
        Err(anyhow!(
            "this backend cannot continue an existing branch; start hq-edge without `branch` and `start_sha`, or hand the work to a helper instead"
        ))
    }
    /// The models the active provider router offers for coding, most preferred first. Empty means
    /// the router picks one itself.
    fn models(&self) -> Vec<String>;
    async fn code(&self, run: CoderRun) -> Result<CoderDone>;
    /// What the checkout changed against the base commit (files and `+`/`-` lines), read before
    /// anything is pushed. `None` means this backend cannot tell, and the push goes ahead
    /// unchecked. An error stops the publish only when the session declared a scope.
    async fn preview(&self, _workspace: &str, _repo: &str) -> Result<Option<DiffStats>> {
        Ok(None)
    }
    /// Pushes `hq/<branch>` and opens or updates its pull request; returns the pull request URL.
    async fn publish(&self, p: Publish<'_>) -> Result<String>;
    /// What the last publish of `workspace` did, when the backend knows.
    fn pushed(&self, _workspace: &str) -> Option<Pushed> {
        None
    }
    async fn ci(&self, repo: &str, branch: &str) -> Result<Ci>;
    /// The output of the formatter checks that failed on `branch`, as printed, for a repair
    /// without a model. Empty when no formatter check failed.
    async fn format_report(&self, _repo: &str, _branch: &str) -> Result<String> {
        Ok(String::new())
    }
    /// Slice 1's `ci_failure_tail`, as text.
    async fn ci_tail(&self, repo: &str, branch: &str) -> Result<String>;
}

#[derive(Debug, Clone)]
pub struct Limits {
    /// Fixes tried after CI fails, before the session blocks.
    pub max_fixes: u32,
    /// Pause between CI checks.
    pub poll: Duration,
    /// CI checks made while a run stays `running`.
    pub max_polls: u32,
    /// Times the coder is sent back to repair files the syntax gate refused, per publish.
    pub max_syntax_fixes: u32,
    /// Formatter failures repaired from the check's own diff, apart from `max_fixes`.
    pub max_format_fixes: u32,
    /// Pause between looks at whether HQ answered a scope-drift escalation.
    pub scope_poll: Duration,
    /// Looks made before the session blocks, nothing pushed, for want of an answer.
    pub scope_max_polls: u32,
}

/// The decline of one push, for leaving the declared scope, that blocks the session.
const MAX_SCOPE_DECLINES: u32 = 3;
/// Times one operation is re-run after the network drops under it, before the failure is reported.
const MAX_OFFLINE_RETRIES: u32 = 5;
/// HQ is woken again about an unanswered escalation after this many looks (an hour at the
/// default pause).
const SCOPE_REWAKE_POLLS: u32 = 720;

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_fixes: super::MAX_FIXES,
            poll: Duration::from_secs(30),
            max_polls: 120,
            max_syntax_fixes: 2,
            max_format_fixes: 2,
            scope_poll: Duration::from_secs(5),
            scope_max_polls: 17_280,
        }
    }
}

/// The lane name a coder model is rested under in `lane_health`.
pub fn model_lane(model: &str) -> String {
    format!("{}:{model}", super::HARNESS)
}

pub struct Machine {
    pub db: Arc<Database>,
    pub steps: Arc<dyn Steps>,
    pub limits: Limits,
    pub session_id: String,
    /// Optional escalator run immediately when the session blocks with `local_build_needed:`.
    pub escalator: Option<Arc<dyn super::escalate::Escalator>>,
    /// Connectivity gate this session pauses on; the process-wide one in production.
    pub network: Arc<super::progress::NetworkGate>,
}

/// Where the machine is in its walk; a checkpoint's phase maps back onto one of these.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Clone,
    Edit,
    Publish,
    Wait,
    Diagnose,
}

pub(super) enum Halt {
    Stopped(Phase),
    Failed(String),
    /// The coder changed no file and nothing was pushed before.
    Unchanged,
}

pub(super) type Step<T> = std::result::Result<T, Halt>;

impl Machine {
    fn event(&self, kind: &str, detail: serde_json::Value) {
        let (id, text, kind) = (
            self.session_id.clone(),
            detail.to_string(),
            kind.to_string(),
        );
        if let Err(e) = self
            .db
            .with_conn(move |c| registry::record_event(c, &id, &kind, "hq-edge", Some(&text)))
        {
            tracing::warn!(session = %self.session_id, error = %e, "could not record an edge event");
        }
    }

    fn row(&self) -> Result<hq_db::edge_sessions::EdgeRow> {
        let id = self.session_id.clone();
        self.db
            .with_conn(move |c| hq_db::edge_sessions::get(c, &id))?
            .ok_or_else(|| anyhow!("edge session {} has no state", self.session_id))
    }

    fn enter(&self, phase: Phase) -> Step<()> {
        let id = self.session_id.clone();
        let word = phase.as_str();
        self.db
            .with_conn(move |c| hq_db::edge_sessions::set_phase(c, &id, word))
            .map_err(fail)?;
        super::logs::append(&self.session_id, &format!("phase -> {word}"));
        self.event("phase", json!({ "phase": word }));
        super::progress::emit_for_session(&self.db, &self.session_id);
        self.check_stop(phase)
    }

    /// Runs a network operation, pausing first when offline. When it fails and connectivity is now
    /// reported down (it dropped after the preflight), waits for the network and runs it again
    /// instead of surfacing the transport error. Only for operations that are safe to repeat.
    pub(super) async fn online_retry<T, F, Fut>(&self, at: Phase, mut op: F) -> Step<Result<T>>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        let mut retries = 0;
        loop {
            self.wait_if_offline(at).await?;
            match op().await {
                Err(e) if !self.network.is_online() && retries < MAX_OFFLINE_RETRIES => {
                    retries += 1;
                    super::logs::append(
                        &self.session_id,
                        &format!("network dropped during {}, will retry: {e:#}", at.as_str()),
                    );
                }
                other => return Ok(other),
            }
        }
    }

    async fn wait_if_offline(&self, at: Phase) -> Step<()> {
        if self.network.is_online() {
            return Ok(());
        }
        super::logs::append(&self.session_id, "paused: waiting for network");
        self.event("network_paused", json!({ "phase": at.as_str() }));
        super::progress::emit_for_session(&self.db, &self.session_id);
        self.network.wait_online().await;
        self.check_stop(at)?;
        super::logs::append(&self.session_id, "resumed: network restored");
        self.event("network_resumed", json!({ "phase": at.as_str() }));
        super::progress::emit_for_session(&self.db, &self.session_id);
        Ok(())
    }

    fn check_stop(&self, at: Phase) -> Step<()> {
        match self.row().map_err(fail)?.stop_requested {
            true => Err(Halt::Stopped(at)),
            false => Ok(()),
        }
    }

    fn set_task(&self, status: &str, reason: Option<&str>) {
        let Ok(row) = self.row() else { return };
        let Some(task) = row.task_id else { return };
        let (status, reason) = (status.to_string(), reason.map(str::to_string));
        let res = self.db.with_conn(move |c| {
            let patch = hq_db::tasks::TaskPatch {
                status: Some(status),
                blocked_reason: reason.map(Some),
                ..Default::default()
            };
            let ctx = hq_db::tasks::WriteCtx {
                actor: Some("hq-edge"),
                ..Default::default()
            };
            hq_db::tasks::update_task_as(c, &task, &patch, None, &ctx).map(|_| ())
        });
        if let Err(e) = res {
            tracing::warn!(session = %self.session_id, error = %e, "could not move the edge task");
        }
    }

    fn comment(&self, text: String) {
        let Ok(row) = self.row() else { return };
        let Some(task) = row.task_id else { return };
        let _ = self.db.with_conn(move |c| {
            hq_db::tasks::add_comment(c, &task, "hq-edge", &text, None).map(|_| ())
        });
    }

    /// Runs the coder once, resting a model that is unavailable and trying the next, and records
    /// what the run cost whatever happens next.
    async fn code(
        &self,
        goal: &str,
        ci_tail: Option<String>,
        syntax: Option<String>,
        attempt: u32,
    ) -> Step<CoderDone> {
        let row = self.row().map_err(fail)?;
        let checkout = PathBuf::from(row.checkout_path.clone().unwrap_or_default());
        let id = self.session_id.clone();
        let steering = self
            .db
            .with_conn(move |c| hq_db::edge_sessions::take_steering(c, &id))
            .map_err(fail)?;
        if !steering.is_empty() {
            self.event("steering_applied", json!({ "notes": steering.len() }));
        }
        let now = chrono::Utc::now().timestamp();
        let models = self.steps.models();
        let mut candidates: Vec<Option<String>> = Vec::new();
        let mut resting = Vec::new();
        for m in &models {
            match hq_db::lane_health::active_for(&self.db, "local", &model_lane(m), now) {
                Ok(Some(c)) => {
                    resting.push(format!("{m} ({}, until {})", c.kind, c.cooldown_until))
                }
                Ok(None) => candidates.push(Some(m.clone())),
                // Fail closed: a lane table that cannot be read must not read as "healthy".
                Err(e) => {
                    return Err(Halt::Failed(format!(
                        "could not read the health of coder model {m}: {e}"
                    )));
                }
            }
        }
        if models.is_empty() {
            candidates.push(None);
        }
        if candidates.is_empty() {
            return Err(Halt::Failed(format!(
                "every coder model is resting after a failure: {}",
                resting.join(", ")
            )));
        }
        // The whole brief, not only the goal: the goal names the pull request, the brief is the work.
        let id = self.session_id.clone();
        let brief = self
            .db
            .with_conn(move |c| hq_db::session_briefs::get(c, &id))
            .map_err(fail)?
            .unwrap_or_else(|| goal.to_string());
        let computer = self.on_computer(&row)?;
        let mut last = None;
        for model in candidates {
            let run = CoderRun {
                computer: computer.clone(),
                session_id: self.session_id.clone(),
                checkout: checkout.clone(),
                goal: brief.clone(),
                ci_tail: ci_tail.clone(),
                steering: steering.clone(),
                source: source_line(&row),
                model: model.clone(),
                attempt,
                syntax: syntax.clone(),
            };
            super::logs::append(
                &self.session_id,
                &format!(
                    "coder started (attempt {attempt}, model {})",
                    model.as_deref().unwrap_or("router")
                ),
            );
            match self.steps.code(run).await {
                Ok(done) => {
                    self.spend(&done);
                    super::logs::append(
                        &self.session_id,
                        &format!(
                            "coder done ({}, {} in / {} out, ${:.4})",
                            done.model, done.tokens_in, done.tokens_out, done.cost_usd
                        ),
                    );
                    let trimmed = done.summary.trim();
                    let (id, report) = (self.session_id.clone(), trimmed.to_string());
                    let _ = self
                        .db
                        .with_conn(move |c| hq_db::edge_sessions::set_report(c, &id, &report));
                    if super::escalate::is_flag(Some(trimmed)) {
                        return Err(Halt::Failed(trimmed.to_string()));
                    }
                    return Ok(done);
                }
                Err(e) => match e.downcast::<ModelUnavailable>() {
                    Ok(gone) => {
                        let _ = hq_db::lane_health::record_cooldown(
                            &self.db,
                            "local",
                            &model_lane(&gone.model),
                            gone.kind.as_str(),
                            gone.kind.words(),
                            None,
                            chrono::Utc::now().timestamp(),
                        );
                        self.event(
                            "lane_cooldown",
                            json!({ "model": gone.model, "kind": gone.kind.as_str() }),
                        );
                        last = Some(gone.to_string());
                    }
                    Err(other) => return Err(Halt::Failed(format!("{other:#}"))),
                },
            }
        }
        Err(Halt::Failed(
            last.unwrap_or_else(|| "no coder model could run".into()),
        ))
    }

    fn spend(&self, done: &CoderDone) {
        let (id, d) = (self.session_id.clone(), done.clone());
        let _ = self.db.with_conn(move |c| {
            hq_db::edge_sessions::add_spend(c, &id, d.tokens_in, d.tokens_out, d.cost_usd)?;
            hq_db::edge_sessions::set_model(c, &id, &d.model)
        });
        self.event(
            "spend",
            json!({ "model": done.model, "tokens_in": done.tokens_in,
                    "tokens_out": done.tokens_out, "cost_usd": done.cost_usd }),
        );
    }

    /// Publishes, and when the syntax gate refuses the push sends the coder back with the report,
    /// up to `max_syntax_fixes` times. `attempt` keeps the coder's run numbering. Returns `true`
    /// when a syntax repair round edited the checkout, so the caller refreshes its checkpoint.
    async fn publish(&self, goal: &str, attempt: u32) -> Step<bool> {
        let (mut syntax_rounds, mut scope_rounds) = (0, 0);
        loop {
            let (report, steering) = match self.publish_once(goal).await {
                Err(PublishError::Syntax(r)) => {
                    syntax_rounds += 1;
                    self.event(
                        "syntax_rejected",
                        json!({ "round": syntax_rounds, "of": self.limits.max_syntax_fixes, "report": clip(&r.report) }),
                    );
                    if syntax_rounds > self.limits.max_syntax_fixes {
                        return Err(Halt::Failed(format!(
                            "the syntax check still fails after {} repair attempt(s), nothing was pushed:\n{}",
                            self.limits.max_syntax_fixes, r.report
                        )));
                    }
                    (Some(r.report), None)
                }
                Err(PublishError::Scope(steering)) => {
                    scope_rounds += 1;
                    if scope_rounds >= MAX_SCOPE_DECLINES {
                        return Err(Halt::Failed(format!(
                            "HQ declined the edits outside the declared scope {MAX_SCOPE_DECLINES} times and they are still there, nothing was pushed"
                        )));
                    }
                    (None, Some(steering))
                }
                Err(PublishError::Halt(h)) => return Err(h),
                Err(PublishError::Unchanged) => return Err(Halt::Unchanged),
                Ok(()) => return Ok(syntax_rounds + scope_rounds > 0),
            };
            if let Some(note) = steering {
                let id = self.session_id.clone();
                self.db
                    .with_conn(move |c| hq_db::edge_sessions::queue_steering(c, &id, &note))
                    .map_err(fail)?;
            }
            // A fix round sent back must still see the failure it is fixing.
            let tail = match attempt {
                0 => None,
                _ => {
                    let row = self.row().map_err(fail)?;
                    self.steps.ci_tail(&row.repo, &row.branch).await.ok()
                }
            };
            self.enter(if attempt == 0 {
                Phase::Editing
            } else {
                Phase::FixingCi
            })?;
            let done = self.code(goal, tail, report, attempt).await?;
            self.event(
                "coder_done",
                json!({ "attempt": attempt, "round": syntax_rounds + scope_rounds, "summary": clip(&done.summary) }),
            );
            self.enter(Phase::Publishing)?;
        }
    }

    /// Reads what is about to be pushed and, when it leaves the declared scope, pauses until HQ
    /// answers. Returns the diff to report; `Err(PublishError::Scope)` carries the steering of a
    /// decline. A session without a scope, or with every file inside it, never waits.
    async fn scope_gate(
        &self,
        row: &hq_db::edge_sessions::EdgeRow,
    ) -> Result<Option<DiffStats>, PublishError> {
        let stats = match self.steps.preview(&self.session_id, &row.repo).await {
            Ok(Some(stats)) => stats,
            Ok(None) => return Ok(None),
            Err(e) => {
                super::logs::append(&self.session_id, &format!("diff preview failed: {e:#}"));
                // With a scope declared, an unchecked push is not safe.
                if Scope::from_json(&row.scope).is_empty() {
                    return Ok(None);
                }
                return Err(PublishError::Halt(Halt::Failed(format!(
                    "could not check the edits against the declared scope, nothing was pushed: {e:#}"
                ))));
            }
        };
        // Stored whole; the compact form is what events and the completion payload carry.
        let full = serde_json::to_string(&stats).map_err(|e| fail(e.into()))?;
        let id = self.session_id.clone();
        self.db
            .with_conn(move |c| hq_db::edge_sessions::set_diff_stats(c, &id, &full))
            .map_err(fail)?;
        self.event(
            "diff_stats",
            stats.compact(&super::scope::parse_list(&row.approved_out_of_scope)),
        );
        super::progress::emit_for_session(&self.db, &self.session_id);
        let scope = Scope::from_json(&row.scope);
        let approved = super::scope::parse_list(&row.approved_out_of_scope);
        let outside = scope.out_of_scope(&stats, &approved);
        if outside.is_empty() {
            return Ok(Some(stats));
        }
        let (raised, fresh) = drift::raise(&self.db, row, outside.clone(), &stats).map_err(fail)?;
        super::logs::append(
            &self.session_id,
            &format!(
                "paused before pushing: {} outside the declared scope: {}",
                counted(outside.len(), "file"),
                outside.join(", ")
            ),
        );
        if fresh {
            self.event(
                "scope_drift",
                json!({ "seq": raised.seq, "scope": scope.paths(), "out_of_scope": outside, "diff": raised.stats }),
            );
        }
        let mut look = 0;
        loop {
            self.check_stop(Phase::Publishing)?;
            let now = self.row().map_err(fail)?;
            if let Some(d) = drift::load(&now).filter(|d| d.seq == raised.seq) {
                match d.status.as_str() {
                    drift::APPROVED => {
                        super::logs::append(
                            &self.session_id,
                            "HQ approved the out-of-scope files; publishing",
                        );
                        return Ok(Some(stats));
                    }
                    drift::DECLINED => {
                        super::logs::append(&self.session_id, "HQ declined the out-of-scope files");
                        let note = d
                            .note
                            .as_deref()
                            .unwrap_or("Keep the change inside the declared scope.");
                        return Err(PublishError::Scope(format!(
                            "HQ declined publishing: these files are outside the declared scope ({}): {}. Nothing was pushed. Revert them to the base version (delete any file you added), keep the change inside the scope, and then finish. HQ's note: {note}",
                            scope.paths().join(", "),
                            d.files.join(", ")
                        )));
                    }
                    drift::CLOSED => {
                        return Err(PublishError::Halt(Halt::Failed(d.note.unwrap_or_default())));
                    }
                    _ => {}
                }
            }
            let unanswerable = if !self.has_driver()? {
                Some("no chat drives this session (none watches it, or Drive is off)")
            } else if look >= self.limits.scope_max_polls {
                Some("HQ did not answer in time")
            } else {
                None
            };
            if let Some(why) = unanswerable {
                let why = format!(
                    "no scope decision for {} outside the declared scope ({}): {why}; nothing was pushed",
                    counted(outside.len(), "file"),
                    outside.join(", ")
                );
                // False means an answer arrived first: the next look reads it.
                if drift::close(&self.db, &self.session_id, &why).map_err(fail)? {
                    return Err(PublishError::Halt(Halt::Failed(why)));
                }
                continue;
            }
            if look % SCOPE_REWAKE_POLLS == 0 {
                self.wake_hq();
            }
            look += 1;
            tokio::time::sleep(self.limits.scope_poll).await;
        }
    }

    /// Whether a driving turn exists to answer an escalation.
    fn has_driver(&self) -> Step<bool> {
        let id = self.session_id.clone();
        let row = self
            .db
            .with_conn(move |c| registry::get(c, &id))
            .map_err(fail)?;
        Ok(row.is_some_and(|r| r.drive && r.owner_thread.is_some()))
    }

    fn close_drift(&self, why: &str) {
        if let Err(e) = drift::close(&self.db, &self.session_id, why) {
            tracing::warn!(session = %self.session_id, error = %e, "could not close the scope decision");
        }
    }

    /// Tells the driving turn a scope decision waits for it.
    fn wake_hq(&self) {
        let id = self.session_id.clone();
        let woke = self
            .db
            .with_conn(move |c| registry::set_wake(c, &id, registry::WAKE_EDGE_SCOPE_DRIFT))
            .unwrap_or(false);
        self.event("scope_drift_wake", json!({ "notified": woke }));
    }

    async fn publish_once(&self, goal: &str) -> Result<(), PublishError> {
        let row = self.row().map_err(fail)?;
        let branch = row
            .branch
            .strip_prefix("hq/")
            .unwrap_or(&row.branch)
            .to_string();
        let title: String = goal
            .lines()
            .next()
            .unwrap_or("hq-edge change")
            .chars()
            .take(80)
            .collect();
        let stats = self.scope_gate(&row).await?;
        let mut body = format!(
            "Opened by HQ's native edge harness (session {}). CI is the check; a person merges.\n\n{}",
            self.session_id, goal
        );
        let approved = self.approved_in(stats.as_ref());
        if !approved.is_empty() {
            body.push_str(&format!(
                "\n\nFiles outside the declared scope ({}), approved by HQ:\n{}",
                Scope::from_json(&row.scope).paths().join(", "),
                approved
                    .iter()
                    .map(|f| format!("- `{f}`"))
                    .collect::<Vec<_>>()
                    .join("\n")
            ));
        }
        let published = self
            .online_retry(Phase::Publishing, || {
                self.steps.publish(Publish {
                    workspace: &self.session_id,
                    repo: &row.repo,
                    branch: &branch,
                    message: &title,
                    title: &title,
                    body: &body,
                })
            })
            .await?;
        let url = match published {
            Ok(url) => url,
            Err(e) => {
                super::logs::append(&self.session_id, &format!("publish failed: {e:#}"));
                let fresh = row.pr_url.is_none() && row.start_sha.is_none();
                return Err(match e.downcast::<SyntaxRejected>() {
                    Ok(rejected) => PublishError::Syntax(rejected),
                    Err(other) if fresh && other.is::<NothingChanged>() => PublishError::Unchanged,
                    Err(other) => PublishError::Halt(Halt::Failed(format!("{other:#}"))),
                });
            }
        };
        let (id, u) = (self.session_id.clone(), url.clone());
        self.db
            .with_conn(move |c| hq_db::edge_sessions::record_pr(c, &id, &u))
            .map_err(fail)?;
        if let Some(pushed) = self.steps.pushed(&self.session_id) {
            super::report::record_push(&self.db, &self.session_id, &row, &pushed, stats.as_ref());
        }
        let files = super::logs::files_touched(&self.session_id);
        let suffix = if files.is_empty() {
            String::new()
        } else {
            format!(" ({})", counted(files.len(), "file"))
        };
        super::logs::append(
            &self.session_id,
            &format!("published {} -> {url}{suffix}", row.branch),
        );
        self.event("pr", json!({ "url": url }));
        super::progress::emit_for_session(&self.db, &self.session_id);
        Ok(())
    }

    /// The out-of-scope files HQ approved that this push still changes.
    fn approved_in(&self, stats: Option<&DiffStats>) -> Vec<String> {
        let (Some(stats), Ok(row)) = (stats, self.row()) else {
            return Vec::new();
        };
        super::scope::parse_list(&row.approved_out_of_scope)
            .into_iter()
            .filter(|a| stats.files.iter().any(|f| &f.path == a))
            .collect()
    }

    fn load_checkpoint(&self) -> Option<hq_db::edge_checkpoints::Checkpoint> {
        let id = self.session_id.clone();
        self.db
            .with_conn(move |c| hq_db::edge_checkpoints::load(c, &id))
            .ok()
            .flatten()
    }

    /// Writes the resume point: the phase to restart from and what the coder has changed so far.
    fn save_checkpoint(
        &self,
        phase: Phase,
        attempt: u32,
        patches: &[FilePatch],
        baseline: &Baseline,
    ) -> Step<()> {
        let row = self.row().map_err(fail)?;
        let cp = hq_db::edge_checkpoints::Checkpoint {
            session_id: self.session_id.clone(),
            phase: phase.as_str().to_string(),
            branch: row.branch,
            attempt: i64::from(attempt),
            patches: serde_json::to_string(patches).map_err(|e| fail(e.into()))?,
            baseline: serde_json::to_string(baseline).map_err(|e| fail(e.into()))?,
        };
        self.db
            .with_conn(move |c| hq_db::edge_checkpoints::save(c, &cp))
            .map_err(fail)
    }

    fn drop_checkpoint(&self) {
        let id = self.session_id.clone();
        let _ = self
            .db
            .with_conn(move |c| hq_db::edge_checkpoints::delete(c, &id));
    }

    /// Clones the repository, records the checkout and the network bytes it cost, and, for a
    /// takeover, puts the checkout on the branch it continues.
    async fn clone_checkout(&self, row: &hq_db::edge_sessions::EdgeRow) -> Step<PathBuf> {
        let path = self
            .online_retry(Phase::Cloning, || {
                self.steps
                    .clone_repo(&self.session_id, &row.repo, row.base_ref.as_deref())
            })
            .await?
            .map_err(|e| Halt::Failed(format!("{e:#}")))?;
        let bytes = self.steps.clone_bytes(&self.session_id).await;
        let commit = self.steps.cloned_commit(&self.session_id);
        let (id, p) = (self.session_id.clone(), path.display().to_string());
        self.db
            .with_conn(move |c| {
                hq_db::edge_sessions::set_checkout(c, &id, &p)?;
                if let Some(commit) = &commit {
                    hq_db::edge_sessions::set_base_commit(c, &id, commit)?;
                }
                hq_db::edge_checkpoints::add_bytes(c, &id, bytes)
            })
            .map_err(fail)?;
        self.event("clone", json!({ "bytes_transferred": bytes }));
        super::logs::append(&self.session_id, &format!("cloned {}", row.repo));
        if let Some(sha) = &row.start_sha {
            self.steps
                .resume_branch(&path, &row.branch, sha)
                .await
                .map_err(|e| Halt::Failed(format!("could not continue {}: {e:#}", row.branch)))?;
            super::logs::append(
                &self.session_id,
                &format!("resumed branch {} at {sha}", row.branch),
            );
            self.event(
                "resumed_branch",
                json!({ "branch": row.branch, "sha": sha }),
            );
        }
        Ok(path)
    }

    /// The checkout of a resumed session: the folder it left if that is still there, else a fresh
    /// clone (served by the repository cache, so a delta) with the saved patches replayed.
    async fn ensure_checkout(&self, cp: &hq_db::edge_checkpoints::Checkpoint) -> Step<()> {
        let row = self.row().map_err(fail)?;
        if row
            .checkout_path
            .as_deref()
            .is_some_and(|p| std::path::Path::new(p).is_dir())
        {
            return Ok(());
        }
        let path = self.clone_checkout(&row).await?;
        let patches: Vec<FilePatch> = serde_json::from_str(&cp.patches)
            .map_err(|e| Halt::Failed(format!("the checkpoint's patches are unreadable: {e}")))?;
        let n = patches.len();
        tokio::task::spawn_blocking(move || snapshot::apply(&path, &patches))
            .await
            .map_err(|e| Halt::Failed(e.to_string()))?
            .map_err(|e| Halt::Failed(format!("{e:#}")))?;
        self.event("restored", json!({ "patches": n, "from": cp.phase }));
        Ok(())
    }

    /// Where this session's coder runs, with what that computer needs to start from here.
    fn on_computer(&self, row: &hq_db::edge_sessions::EdgeRow) -> Step<Option<OnComputer>> {
        let (Some(host), Some(folder)) = (&row.computer, &row.computer_folder) else {
            return Ok(None);
        };
        let commit = row
            .start_sha
            .clone()
            .or_else(|| row.base_commit.clone())
            .ok_or_else(|| Halt::Failed("HQ does not know which commit this checkout is".into()))?;
        let id = self.session_id.clone();
        let saved = self
            .db
            .with_conn(move |c| hq_db::edge_checkpoints::load(c, &id))
            .map_err(fail)?
            .and_then(|cp| serde_json::from_str::<Baseline>(&cp.baseline).ok())
            .ok_or_else(|| {
                Halt::Failed("HQ has no record of the checkout as it was cloned".into())
            })?;
        let checkout = PathBuf::from(row.checkout_path.clone().unwrap_or_default());
        Ok(Some(OnComputer {
            host: host.clone(),
            folder: folder.clone(),
            commit,
            changes: snapshot::diff(&checkout, &saved),
        }))
    }

    /// What the coder changed since the clone, kept in the checkpoint.
    async fn snapshot(&self, baseline: &Baseline) -> Step<Vec<FilePatch>> {
        let row = self.row().map_err(fail)?;
        let dir = PathBuf::from(row.checkout_path.unwrap_or_default());
        let base = baseline.clone();
        tokio::task::spawn_blocking(move || snapshot::diff(&dir, &base))
            .await
            .map_err(|e| Halt::Failed(e.to_string()))
    }

    async fn run(&self, goal: &str) -> Step<Phase> {
        let resumed = self.load_checkpoint();
        let mut baseline: Baseline = resumed
            .as_ref()
            .and_then(|cp| serde_json::from_str(&cp.baseline).ok())
            .unwrap_or_default();
        let mut patches: Vec<FilePatch> = resumed
            .as_ref()
            .and_then(|cp| serde_json::from_str(&cp.patches).ok())
            .unwrap_or_default();
        let mut attempt = resumed.as_ref().map_or(0, |cp| cp.attempt.max(0) as u32);
        let mut stage = match resumed.as_ref().map(|cp| cp.phase.as_str()) {
            Some("editing") => Stage::Edit,
            Some("publishing") => Stage::Publish,
            Some("waiting_ci") => Stage::Wait,
            Some("diagnosing_ci" | "fixing_ci") => Stage::Diagnose,
            _ => Stage::Clone,
        };
        if let (Some(cp), false) = (&resumed, stage == Stage::Clone) {
            self.event(
                "resumed",
                json!({ "from": cp.phase, "attempt": cp.attempt }),
            );
            self.set_task("in_progress", None);
            if stage != Stage::Wait {
                self.ensure_checkout(cp).await?;
            }
        }
        loop {
            match stage {
                Stage::Clone => {
                    self.enter(Phase::Cloning)?;
                    self.set_task("in_progress", None);
                    let row = self.row().map_err(fail)?;
                    let path = self.clone_checkout(&row).await?;
                    let dir = path.clone();
                    baseline = tokio::task::spawn_blocking(move || snapshot::baseline(&dir))
                        .await
                        .map_err(|e| Halt::Failed(e.to_string()))?;
                    self.save_checkpoint(Phase::Editing, 0, &[], &baseline)?;
                    stage = Stage::Edit;
                }
                Stage::Edit => {
                    self.enter(Phase::Editing)?;
                    let done = self.code(goal, None, None, attempt).await?;
                    self.event(
                        "coder_done",
                        json!({ "attempt": attempt, "summary": clip(&done.summary) }),
                    );
                    patches = self.snapshot(&baseline).await?;
                    super::progress::emit_for_session(&self.db, &self.session_id);
                    self.save_checkpoint(Phase::Publishing, attempt, &patches, &baseline)?;
                    stage = Stage::Publish;
                }
                Stage::Publish => {
                    self.enter(Phase::Publishing)?;
                    if self.publish(goal, attempt).await? {
                        patches = self.snapshot(&baseline).await?;
                        super::progress::emit_for_session(&self.db, &self.session_id);
                    }
                    self.save_checkpoint(Phase::WaitingCi, attempt, &patches, &baseline)?;
                    stage = Stage::Wait;
                }
                Stage::Wait => {
                    self.enter(Phase::WaitingCi)?;
                    match self.wait_ci().await? {
                        Ci::Passed => return Ok(Phase::ReadyForReview),
                        Ci::None => {
                            self.event("ci", json!({ "result": "none" }));
                            return Ok(Phase::ReadyForReview);
                        }
                        Ci::Running => unreachable!("wait_ci loops while CI runs"),
                        Ci::Failed => {}
                    }
                    stage = Stage::Diagnose;
                }
                Stage::Diagnose => {
                    // After a long wait the folder may be gone: get it back before a fix needs it.
                    if let Some(cp) = self.load_checkpoint() {
                        self.ensure_checkout(&cp).await?;
                    }
                    let row = self.row().map_err(fail)?;
                    if self.repair_format(&row, &patches).await? {
                        patches = self.snapshot(&baseline).await?;
                        super::progress::emit_for_session(&self.db, &self.session_id);
                        self.save_checkpoint(Phase::Publishing, attempt, &patches, &baseline)?;
                        stage = Stage::Publish;
                        continue;
                    }
                    if row.fix_attempts >= i64::from(self.limits.max_fixes) {
                        return Err(Halt::Failed(format!(
                            "CI still fails on {} after {} fix attempts",
                            row.branch, row.fix_attempts
                        )));
                    }
                    self.enter(Phase::DiagnosingCi)?;
                    self.wait_if_offline(Phase::DiagnosingCi).await?;
                    let tail = self
                        .steps
                        .ci_tail(&row.repo, &row.branch)
                        .await
                        .map_err(|e| {
                            Halt::Failed(format!("could not read the CI failure: {e:#}"))
                        })?;
                    if let Some(first_line) = tail.lines().find(|l| !l.trim().is_empty()) {
                        super::logs::append(&self.session_id, &format!("ci failure: {first_line}"));
                    }
                    let id = self.session_id.clone();
                    attempt = self
                        .db
                        .with_conn(move |c| hq_db::edge_sessions::count_fix(c, &id))
                        .map_err(fail)? as u32;
                    let failed = super::report::failed_checks(&tail);
                    super::logs::append(
                        &self.session_id,
                        &format!("CI repair {attempt} of {}: {failed}", self.limits.max_fixes),
                    );
                    self.event(
                        "fix_attempt",
                        json!({ "attempt": attempt, "of": self.limits.max_fixes, "failed": failed }),
                    );
                    self.save_checkpoint(Phase::FixingCi, attempt, &patches, &baseline)?;
                    self.enter(Phase::FixingCi)?;
                    let done = self.code(goal, Some(tail), None, attempt).await?;
                    self.event(
                        "coder_done",
                        json!({ "attempt": attempt, "summary": clip(&done.summary) }),
                    );
                    patches = self.snapshot(&baseline).await?;
                    super::progress::emit_for_session(&self.db, &self.session_id);
                    self.save_checkpoint(Phase::Publishing, attempt, &patches, &baseline)?;
                    stage = Stage::Publish;
                }
            }
        }
    }

    /// Applies the diff a failed formatter check printed, when it moves only layout in files this
    /// session changed. `false` leaves the checkout as it was, for the coder to look at.
    async fn repair_format(
        &self,
        row: &hq_db::edge_sessions::EdgeRow,
        patches: &[FilePatch],
    ) -> Step<bool> {
        let done = super::report::format_fixes(&self.db, &self.session_id);
        if done >= self.limits.max_format_fixes {
            return Ok(false);
        }
        self.wait_if_offline(Phase::DiagnosingCi).await?;
        let printed = match self.steps.format_report(&row.repo, &row.branch).await {
            Ok(printed) => printed,
            Err(e) => {
                super::logs::append(
                    &self.session_id,
                    &format!("could not read the format check: {e:#}"),
                );
                return Ok(false);
            }
        };
        let hunks = super::fmt_fix::parse(&printed);
        if hunks.is_empty() {
            return Ok(false);
        }
        let changed: Vec<String> = patches
            .iter()
            .filter(|p| matches!(p, FilePatch::Write { .. }))
            .map(|p| p.path().to_string())
            .collect();
        let checkout = PathBuf::from(row.checkout_path.clone().unwrap_or_default());
        let applied =
            tokio::task::spawn_blocking(move || super::fmt_fix::apply(&checkout, &changed, &hunks))
                .await
                .map_err(|e| Halt::Failed(e.to_string()))?;
        let files = match applied {
            Ok(files) if !files.is_empty() => files,
            Ok(_) => return Ok(false),
            Err(e) => {
                super::logs::append(
                    &self.session_id,
                    &format!("the format diff was not applied, the coder takes it: {e:#}"),
                );
                return Ok(false);
            }
        };
        super::logs::append(
            &self.session_id,
            &format!(
                "formatted {} from the check's own diff, no model used",
                files.join(", ")
            ),
        );
        self.event("format_fix", json!({ "files": files }));
        Ok(true)
    }

    async fn wait_ci(&self) -> Step<Ci> {
        let row = self.row().map_err(fail)?;
        let mut noted_running = false;
        for _ in 0..self.limits.max_polls {
            self.check_stop(Phase::WaitingCi)?;
            let polled = self
                .online_retry(Phase::WaitingCi, || self.steps.ci(&row.repo, &row.branch))
                .await?;
            match polled {
                Ok(Ci::Running) => {
                    if !noted_running {
                        super::logs::append(&self.session_id, "ci check: running");
                        noted_running = true;
                    }
                    tokio::time::sleep(self.limits.poll).await
                }
                Ok(done) => {
                    let result = format!("{done:?}").to_lowercase();
                    super::logs::append(&self.session_id, &format!("ci check: {result}"));
                    self.event("ci", json!({ "result": result }));
                    return Ok(done);
                }
                Err(e) => {
                    super::logs::append(&self.session_id, &format!("ci check error: {e:#}"));
                    return Err(Halt::Failed(format!("could not read CI: {e:#}")));
                }
            }
        }
        Err(Halt::Failed(format!(
            "CI on {} was still running after {} checks",
            row.branch, self.limits.max_polls
        )))
    }

    /// Runs the session to the end and leaves it in `ready_for_review` or `blocked`, with the task
    /// released to match and the registry row settled.
    pub async fn drive(&self, goal: &str) -> Phase {
        let end = match self.run(goal).await {
            Ok(phase) => phase,
            Err(Halt::Unchanged) => {
                self.finish_unchanged();
                return Phase::ReadyForReview;
            }
            Err(Halt::Stopped(at)) => {
                self.finish_stopped(at);
                return Phase::Stopped;
            }
            Err(Halt::Failed(reason)) => {
                self.finish_blocked(&reason);
                return self.escalate_if_flagged(&reason).await;
            }
        };
        self.finish_ready();
        end
    }

    /// When a session blocks with `local_build_needed:`, escalate immediately instead of waiting
    /// for the periodic supervisor sweep.
    async fn escalate_if_flagged(&self, reason: &str) -> Phase {
        if !super::escalate::is_flag(Some(reason)) {
            return Phase::Blocked;
        }
        let Some(esc) = &self.escalator else {
            return Phase::Blocked;
        };
        match super::escalate::escalate(&self.db, &self.session_id, &**esc).await {
            Ok(super::escalate::Outcome::Promoted { host, to_session }) => {
                self.event(
                    "escalated",
                    json!({ "outcome": "promoted", "host": host, "to_session": to_session }),
                );
                Phase::HandedOver
            }
            Ok(super::escalate::Outcome::Waiting { why, .. }) => {
                self.event("escalated", json!({ "outcome": "waiting", "why": why }));
                Phase::Blocked
            }
            Ok(super::escalate::Outcome::Failed { host, why }) => {
                self.event(
                    "escalated",
                    json!({ "outcome": "failed", "host": host, "why": why }),
                );
                Phase::Blocked
            }
            Ok(super::escalate::Outcome::Nothing) => Phase::Blocked,
            Err(e) => {
                tracing::warn!(
                    session = %self.session_id,
                    error = %e,
                    "hq-edge: immediate escalation at block time failed"
                );
                Phase::Blocked
            }
        }
    }

    fn spend_line(&self) -> String {
        match self.row() {
            Ok(r) => super::spend(&r),
            Err(_) => String::new(),
        }
    }

    fn settle(&self, status: &str) {
        let id = self.session_id.clone();
        let status = status.to_string();
        let _ = self.db.with_conn(move |c| {
            // A stop already settled the row as stopped; it stays so.
            if registry::get(c, &id)?.is_some_and(|r| r.status == registry::STATUS_RUNNING) {
                let _ = registry::set_wake(c, &id, registry::WAKE_EDGE_TERMINAL)?;
                registry::set_status(c, &id, &status)?;
            }
            Ok(())
        });
    }

    fn save_log_snapshot(&self) {
        let snap = super::logs::snapshot_text(&self.session_id);
        if snap.is_empty() {
            return;
        }
        let id = self.session_id.clone();
        let _ = self
            .db
            .with_conn(move |c| registry::set_last_snapshot(c, &id, &snap));
    }

    fn finish_ready(&self) {
        let id = self.session_id.clone();
        let _ = self
            .db
            .with_conn(move |c| hq_db::edge_sessions::set_phase(c, &id, "ready_for_review"));
        let pr = self.row().ok().and_then(|r| r.pr_url).unwrap_or_default();
        let spend = self.spend_line();
        super::logs::append(
            &self.session_id,
            &format!("ready_for_review: {pr} ({spend})"),
        );
        self.save_log_snapshot();
        self.drop_checkpoint();
        let (diff, diff_line) = self.completion_diff();
        self.event("ready_for_review", json!({ "pr": pr, "diff": diff }));
        super::progress::emit_for_session(&self.db, &self.session_id);
        self.set_task("ready_for_review", None);
        let history = super::report::History::read(&self.db, &self.session_id).lines();
        self.comment(format!(
            "Ready for review: {pr}\n{diff_line}{history}Spend: {spend}"
        ));
        self.settle(registry::STATUS_EXITED);
    }

    /// The compact diff stats of what was published, and the lines that say so on the task.
    fn completion_diff(&self) -> (serde_json::Value, String) {
        let Ok(row) = self.row() else {
            return (serde_json::Value::Null, String::new());
        };
        let Some(stats) = super::scope::parse_stats(row.diff_stats.as_deref()) else {
            return (serde_json::Value::Null, String::new());
        };
        let approved: Vec<String> = super::scope::parse_list(&row.approved_out_of_scope)
            .into_iter()
            .filter(|a| stats.files.iter().any(|f| &f.path == a))
            .collect();
        let mut line = format!("Diff: {}\n", stats.line());
        if !approved.is_empty() {
            line.push_str(&format!(
                "Out-of-scope files approved by HQ: {}\n",
                approved.join(", ")
            ));
        }
        (stats.compact(&approved), line)
    }

    /// The coder looked and changed no file: a review, a check, or a job it found already done.
    /// Its report is the result, so it goes to whoever asked instead of reading as a failure.
    fn finish_unchanged(&self) {
        let id = self.session_id.clone();
        let _ = self
            .db
            .with_conn(move |c| hq_db::edge_sessions::set_phase(c, &id, "ready_for_review"));
        let report = self.row().ok().and_then(|r| r.report).unwrap_or_default();
        let spend = self.spend_line();
        super::logs::append(
            &self.session_id,
            &format!("finished without changing any file ({spend})"),
        );
        self.save_log_snapshot();
        self.drop_checkpoint();
        self.event("ready_for_review", json!({ "pr": "", "unchanged": true }));
        super::progress::emit_for_session(&self.db, &self.session_id);
        self.set_task("ready_for_review", None);
        self.comment(format!(
            "Finished without changing any file.\nReport: {report}\nSpend: {spend}"
        ));
        self.settle(registry::STATUS_EXITED);
    }

    fn finish_blocked(&self, reason: &str) {
        self.close_drift(reason);
        let (id, r) = (self.session_id.clone(), reason.to_string());
        let _ = self.db.with_conn(move |c| {
            hq_db::edge_sessions::set_phase(c, &id, "blocked")?;
            hq_db::edge_sessions::set_blocked(c, &id, &r)
        });
        let spend = self.spend_line();
        super::logs::append(&self.session_id, &format!("blocked: {reason} ({spend})"));
        self.save_log_snapshot();
        self.event("blocked", json!({ "reason": reason }));
        super::progress::emit_for_session(&self.db, &self.session_id);
        let clipped: String = reason
            .chars()
            .take(hq_db::tasks::MAX_BLOCK_TEXT_CHARS)
            .collect();
        self.set_task("blocked", Some(&clipped));
        let history = super::report::History::read(&self.db, &self.session_id).lines();
        self.comment(format!(
            "Blocked: {reason}\n{history}Spend: {spend}\nAsk the owner how to proceed, or retry once the cause is fixed."
        ));
        self.settle(registry::STATUS_EXITED);
    }

    pub fn finish_stopped(&self, at: Phase) {
        let reason = format!("stopped on request during {at}");
        self.close_drift(&reason);
        let (id, r) = (self.session_id.clone(), reason.clone());
        let _ = self.db.with_conn(move |c| {
            hq_db::edge_sessions::set_phase(c, &id, Phase::Stopped.as_str())?;
            hq_db::edge_sessions::set_blocked(c, &id, &r)
        });
        self.drop_checkpoint();
        let spend = self.spend_line();
        super::logs::append(&self.session_id, &format!("stopped during {at} ({spend})"));
        self.save_log_snapshot();
        self.event("stopped", json!({ "during": at.as_str() }));
        super::progress::emit_for_session(&self.db, &self.session_id);
        // Asked to stop is not a failure: the task goes back to the queue.
        self.set_task("to_do", None);
        self.comment(format!("Stopped during {at}. Spend: {spend}"));
        self.settle(registry::STATUS_STOPPED);
    }
}

/// What the coder is told its folder holds.
fn source_line(row: &hq_db::edge_sessions::EdgeRow) -> String {
    let mut line = match &row.base_ref {
        Some(base) => format!("{} at `{base}`", row.repo),
        None => format!("{} at its default branch", row.repo),
    };
    if let Some(commit) = &row.base_commit {
        line.push_str(&format!(", commit {commit}"));
    }
    line
}

enum PublishError {
    /// Nothing to push, on a session that has pushed nothing: the run only looked.
    Unchanged,
    Syntax(SyntaxRejected),
    /// HQ declined the out-of-scope files; the text is the steering for the coder.
    Scope(String),
    Halt(Halt),
}

impl From<Halt> for PublishError {
    fn from(h: Halt) -> Self {
        PublishError::Halt(h)
    }
}

fn fail(e: anyhow::Error) -> Halt {
    Halt::Failed(format!("{e:#}"))
}

fn clip(s: &str) -> String {
    s.chars().take(400).collect()
}

/// Steps for a machine that only settles a session nobody drives.
pub struct Inert;

#[async_trait]
impl Steps for Inert {
    async fn clone_repo(&self, _: &str, _: &str, _base: Option<&str>) -> Result<PathBuf> {
        Err(anyhow!("inert"))
    }
    fn models(&self) -> Vec<String> {
        Vec::new()
    }
    async fn code(&self, _: CoderRun) -> Result<CoderDone> {
        Err(anyhow!("inert"))
    }
    async fn publish(&self, _: Publish<'_>) -> Result<String> {
        Err(anyhow!("inert"))
    }
    async fn ci(&self, _: &str, _: &str) -> Result<Ci> {
        Err(anyhow!("inert"))
    }
    async fn ci_tail(&self, _: &str, _: &str) -> Result<String> {
        Err(anyhow!("inert"))
    }
}
