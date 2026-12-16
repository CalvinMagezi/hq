//! S1 fleet governance rules:
//! 1. Internal vs external taint provenance (including `github_read` on allowlisted repos).
//! 2. Unasked sandboxed `harness_session_spawn` / `harness_session_resume` on allowlisted/granted
//!    repos with `hq/*` worktree branches (or detached review worktrees), normal sandbox, and valid
//!    command policy when chat taint is clean or internal-only.
//! 3. Bounded automated helper spawns (max 2 fix rounds per task/PR, escalating on round 3) and
//!    pushes to the existing `hq/*` branch on internal repo events (CI failure on `hq/*` PR or
//!    `report_review` verdict on a tracked task) when covered by an active `job_card` or repository
//!    grant. Web-tainted automated turns stay blocked.

use hq_db::Database;
use serde_json::Value;

use super::taint::{
    AutoFixRoundTracker, InternalRepoEvent, MAX_AUTO_FIX_ROUNDS, TaintProvenance, TaintTracker,
    is_hq_branch,
};

/// Context needed to evaluate S1 rules without touching global state when tests pass explicit
/// overrides.
pub(super) struct S1Context<'a> {
    pub taint: &'a TaintTracker,
    pub allowed_repos: Option<&'a [String]>,
    pub db: Option<&'a Database>,
    pub job_scope: Option<&'a str>,
    pub auto_fix_rounds: &'a AutoFixRoundTracker,
}

impl<'a> S1Context<'a> {
    fn now() -> i64 {
        chrono::Utc::now().timestamp()
    }

    fn effective_allowed_repos(&self) -> Vec<String> {
        if let Some(repos) = self.allowed_repos {
            return repos.to_vec();
        }
        hq_core::config::HqConfig::load()
            .map(|c| c.github_write.repos)
            .unwrap_or_default()
    }

    /// Whether `repo` (`owner/name`) is allowlisted in config or covered by an active repository
    /// grant or job card.
    pub(super) fn repo_is_allowlisted_or_granted(&self, repo: &str) -> bool {
        let repo = repo.trim();
        if repo.is_empty() {
            return false;
        }
        if self
            .effective_allowed_repos()
            .iter()
            .any(|r| r.trim().eq_ignore_ascii_case(repo))
        {
            return true;
        }
        let Some(db) = self.db else {
            return false;
        };
        hq_tools::harness_session::job_card::covers_repo_or_grant(
            db,
            self.job_scope,
            repo,
            None,
            Self::now(),
        )
    }

    /// Provenance of a `github_read` call: `Internal` when it targets an allowlisted/granted repo,
    /// `External` otherwise.
    pub(super) fn github_read_provenance(&self, args: &Value) -> TaintProvenance {
        match github_read_repo(args) {
            Some(repo) if self.repo_is_allowlisted_or_granted(&repo) => TaintProvenance::Internal,
            _ => TaintProvenance::External,
        }
    }

    /// Whether `tool` with `args` is a sandboxed `harness_session_spawn` or
    /// `harness_session_resume` targeting an allowlisted/granted repo on an `hq/*` worktree branch
    /// (or detached review worktree) with normal sandbox and valid command policy, and chat taint is
    /// only from internal reads (or clean).
    pub(super) fn is_exempt_sandboxed_launch(&self, tool: &str, args: &Value) -> bool {
        if !matches!(tool, "harness_session_spawn" | "harness_session_resume") {
            return false;
        }
        if !self.taint.is_internal_only() {
            return false;
        }
        if !normal_sandbox(tool, args, self.db, Self::now()) {
            return false;
        }
        if !valid_command_policy(tool, args, self.db) {
            return false;
        }
        let Some(repo) = launch_repo(tool, args, self.db, self.job_scope, self.taint, Self::now())
        else {
            return false;
        };
        if !self.repo_is_allowlisted_or_granted(&repo) {
            return false;
        }
        valid_worktree_target(tool, args, self.db, self.job_scope, Self::now())
    }

    /// Evaluate S1 automated-turn rules for an unattended turn triggered by an internal repo event.
    ///
    /// Returns:
    /// - `Some(Ok(()))` when the call is permitted under S1 automated rules.
    /// - `Some(Err(msg))` when the call is explicitly refused with an escalation (e.g. round 3).
    /// - `None` when S1 automated rules do not apply (fall through to standard governance).
    pub(super) fn automated_decision(
        &self,
        tool: &str,
        args: &Value,
        push_tripped: bool,
    ) -> Option<Result<(), String>> {
        if !self.taint.is_internal_repo_event_turn() {
            return None;
        }
        // Web-tainted automated turns are always blocked.
        if !self.taint.is_internal_only() {
            return None;
        }
        let event = self.taint.internal_repo_event()?;
        if matches!(tool, "harness_session_spawn" | "harness_session_resume") {
            return self.automated_launch_decision(tool, args, &event);
        }
        if is_push_tool(tool, args) {
            return self.automated_push_decision(tool, args, &event, push_tripped);
        }
        None
    }

    fn automated_launch_decision(
        &self,
        tool: &str,
        args: &Value,
        event: &InternalRepoEvent,
    ) -> Option<Result<(), String>> {
        if !self.is_exempt_sandboxed_launch(tool, args) {
            return None;
        }
        let key = event.round_key();
        match self.auto_fix_rounds.try_claim_round(&key) {
            Ok(_round) => Some(Ok(())),
            Err(attempted) => Some(Err(format!(
                "Escalating to owner: automated fix round {attempted} for {} was refused \
                 because the {MAX_AUTO_FIX_ROUNDS}-round automated fix cap has been reached. \
                 Summarize what failed in the first {MAX_AUTO_FIX_ROUNDS} rounds and wait for \
                 the owner's direction.",
                event.label()
            ))),
        }
    }

    fn automated_push_decision(
        &self,
        tool: &str,
        args: &Value,
        event: &InternalRepoEvent,
        push_tripped: bool,
    ) -> Option<Result<(), String>> {
        if push_tripped {
            return None;
        }
        let db = self.db?;
        let (repo, branch) = push_target(tool, args, event)?;
        if !is_hq_branch(&branch) {
            return None;
        }
        // When the triggering event names an existing hq/* branch, only pushes to that branch are
        // permitted.
        if let Some(expected_branch) = event.branch()
            && branch != expected_branch
        {
            return None;
        }
        if hq_tools::harness_session::job_card::covers_repo_or_grant(
            db,
            self.job_scope,
            &repo,
            Some(&branch),
            Self::now(),
        ) {
            Some(Ok(()))
        } else {
            None
        }
    }
}

/// Extract `owner/name` from `github_read` arguments (`repo` field or `repos/<owner>/<name>/...`
/// endpoint).
pub(super) fn github_read_repo(args: &Value) -> Option<String> {
    if let Some(repo) = args
        .get("repo")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| looks_like_repo_slug(s))
    {
        return Some(repo.to_string());
    }
    let endpoint = args.get("endpoint").and_then(Value::as_str)?.trim();
    let trimmed = endpoint.trim_start_matches('/');
    let mut parts = trimmed.split('/');
    let first = parts.next()?;
    if !first.eq_ignore_ascii_case("repos") {
        return None;
    }
    let owner = parts.next()?.trim();
    let name = parts.next()?.trim();
    let slug = format!("{owner}/{name}");
    looks_like_repo_slug(&slug).then_some(slug)
}

fn looks_like_repo_slug(s: &str) -> bool {
    let Some((owner, name)) = s.split_once('/') else {
        return false;
    };
    !owner.is_empty()
        && !name.is_empty()
        && !name.contains('/')
        && !s.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn normal_sandbox(tool: &str, args: &Value, db: Option<&Database>, now: i64) -> bool {
    if hq_tools::harness_session::unsandboxed::requested(args) {
        return false;
    }
    if let Some(v) = args.get("sandbox").filter(|v| !v.is_null()) {
        let ok = v
            .as_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("on") || s.trim().is_empty());
        if !ok {
            return false;
        }
    }
    if tool == "harness_session_resume"
        && let Some(session_id) = args
            .get("session_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        let Some(db) = db else {
            return false;
        };
        if !matches!(
            hq_tools::harness_session::unsandboxed::in_force(db, session_id, now),
            Ok(None)
        ) {
            return false;
        }
    }
    true
}

fn valid_command_policy(tool: &str, args: &Value, db: Option<&Database>) -> bool {
    let configured = hq_core::config::HqConfig::load()
        .map(|c| c.agent_host.command_policies)
        .unwrap_or_default();
    if let Some(raw) = args
        .get("policy")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if raw.eq_ignore_ascii_case("none") {
            return false;
        }
        return matches!(
            hq_core::command_policy::resolve(raw, &configured),
            Ok(Some(_))
        );
    }
    if tool == "harness_session_resume" {
        let Some(db) = db else {
            return false;
        };
        let Some(session_id) = args
            .get("session_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return false;
        };
        if db
            .with_conn(|c| hq_db::session_policies::get(c, session_id))
            .ok()
            .flatten()
            .is_some()
        {
            return true;
        }
        return db
            .with_conn(|c| hq_db::harness_sessions_registry::get(c, session_id))
            .ok()
            .flatten()
            .is_some_and(|row| matches!(row.purpose.as_str(), "code" | "review"));
    }
    // For harness_session_spawn with policy omitted: default is `builder` for code and `reviewer`
    // for review; other purposes default to `none`.
    let purpose = args
        .get("purpose")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    purpose.is_empty()
        || purpose.eq_ignore_ascii_case("code")
        || purpose.eq_ignore_ascii_case("review")
}

fn launch_repo(
    tool: &str,
    args: &Value,
    db: Option<&Database>,
    job_scope: Option<&str>,
    taint: &TaintTracker,
    now: i64,
) -> Option<String> {
    if let Some(repo) = args
        .get("repo")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| looks_like_repo_slug(s))
    {
        return Some(repo.to_string());
    }
    if tool == "harness_session_resume"
        && let (Some(db), Some(session_id)) = (
            db,
            args.get("session_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty()),
        )
        && let Some(checkout) = db
            .with_conn(|c| hq_db::session_checkouts::get(c, session_id))
            .ok()
            .flatten()
        && let Some(repo) = checkout.repo.as_deref().filter(|r| looks_like_repo_slug(r))
    {
        return Some(repo.to_string());
    }
    if let (Some(db), Some(scope)) = (db, job_scope)
        && let Some(card) = hq_db::job_cards::active_for_scope(db, scope, now)
            .ok()
            .flatten()
        && looks_like_repo_slug(&card.repo)
    {
        let requested_card = hq_tools::harness_session::job_card::requested(args);
        let cwd_matches = args
            .get("cwd")
            .and_then(Value::as_str)
            .is_some_and(|cwd| cwd.trim() == card.folder);
        if requested_card || cwd_matches {
            return Some(card.repo);
        }
    }
    taint
        .internal_repo_event()
        .and_then(|e| e.repo().map(str::to_string))
        .filter(|r| looks_like_repo_slug(r))
}

fn is_review_session(tool: &str, args: &Value, db: Option<&Database>) -> bool {
    if args
        .get("purpose")
        .and_then(Value::as_str)
        .is_some_and(|p| p.trim().eq_ignore_ascii_case("review"))
    {
        return true;
    }
    if args
        .get("policy")
        .and_then(Value::as_str)
        .is_some_and(|p| p.trim().eq_ignore_ascii_case("reviewer"))
    {
        return true;
    }
    if tool == "harness_session_resume"
        && let (Some(db), Some(session_id)) = (
            db,
            args.get("session_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty()),
        )
    {
        return db
            .with_conn(|c| hq_db::harness_sessions_registry::get(c, session_id))
            .ok()
            .flatten()
            .is_some_and(|row| row.purpose == "review");
    }
    false
}

fn valid_worktree_target(
    tool: &str,
    args: &Value,
    db: Option<&Database>,
    job_scope: Option<&str>,
    now: i64,
) -> bool {
    let review = is_review_session(tool, args, db);
    if let Some(wt) = args.get("worktree").and_then(Value::as_object) {
        if let Some(branch) = wt
            .get("branch")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return is_hq_branch(branch);
        }
        if let Some(detached) = wt
            .get("detached")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return review
                && !detached
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control());
        }
        return false;
    }
    // A job_card spawn forces the card's own hq/* worktree branch.
    if tool == "harness_session_spawn"
        && hq_tools::harness_session::job_card::requested(args)
        && let (Some(db), Some(scope)) = (db, job_scope)
        && let Some(card) = hq_db::job_cards::active_for_scope(db, scope, now)
            .ok()
            .flatten()
    {
        return is_hq_branch(&card.branch);
    }
    if tool == "harness_session_resume"
        && let (Some(db), Some(session_id)) = (
            db,
            args.get("session_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty()),
        )
        && let Some(checkout) = db
            .with_conn(|c| hq_db::session_checkouts::get(c, session_id))
            .ok()
            .flatten()
    {
        if let Some(branch) = checkout.branch.as_deref() {
            return is_hq_branch(branch);
        }
        if let Some(detached) = checkout.detached.as_deref().map(str::trim) {
            return review && !detached.is_empty();
        }
    }
    false
}

pub(super) fn is_push_tool(tool: &str, args: &Value) -> bool {
    tool == "github_write"
        || (tool == hq_tools::host_run::TOOL && hq_tools::host_run::is_hq_push(args))
}

fn push_target(tool: &str, args: &Value, event: &InternalRepoEvent) -> Option<(String, String)> {
    if tool == "github_write" {
        let repo = args
            .get("repo")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| looks_like_repo_slug(s))
            .map(str::to_string)
            .or_else(|| event.repo().map(str::to_string))?;
        let raw_branch = args.get("branch").and_then(Value::as_str)?.trim();
        if raw_branch.is_empty() {
            return None;
        }
        let branch = if raw_branch.starts_with("hq/") {
            raw_branch.to_string()
        } else {
            format!("hq/{raw_branch}")
        };
        return Some((repo, branch));
    }
    if tool == hq_tools::host_run::TOOL && hq_tools::host_run::is_hq_push(args) {
        let argv = args.get("argv")?.as_array()?;
        let branch = argv
            .iter()
            .rev()
            .filter_map(Value::as_str)
            .find(|w| is_hq_branch(w))?
            .trim()
            .to_string();
        let repo = args
            .get("repo")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| looks_like_repo_slug(s))
            .map(str::to_string)
            .or_else(|| event.repo().map(str::to_string))?;
        return Some((repo, branch));
    }
    None
}

#[cfg(test)]
#[path = "fleet_s1_tests.rs"]
mod tests;
