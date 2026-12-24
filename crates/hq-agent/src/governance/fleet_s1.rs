//! S1 fleet governance rules:
//! 1. Internal vs external taint provenance (verified allowlisted-repo metadata/CI `github_read`,
//!    internal-provenance `vault_read`, allowlisted-repo `host_run` workspace commands, and
//!    sandboxed allowlisted-repo `harness_session_logs`; everything else fails closed to `External`).
//! 2. Unasked sandboxed `harness_session_spawn` / `harness_session_resume` on verified
//!    allowlisted/granted repos with `hq/*` worktree branches (or detached review worktrees),
//!    normal sandbox, and valid command policy when chat taint is clean or internal-only.
//! 3. Bounded automated helper spawns (max 2 fix rounds per task/PR persisted in SQLite,
//!    escalating on round 3) and pushes to the existing `hq/*` branch on internal repo events
//!    (CI failure on `hq/*` PR or `report_review` verdict on a tracked task) when covered by an
//!    active `job_card` or repository grant. Web-tainted automated turns stay blocked.

use std::path::{Path, PathBuf};

use hq_core::publish_check::{is_protected_branch, repo_slug_of_url};
use hq_db::Database;
use serde_json::Value;

use super::taint::{
    AutoFixRoundTracker, InternalRepoEvent, MAX_AUTO_FIX_ROUNDS, TaintProvenance, TaintTracker,
    classify_source_provenance, is_hq_branch,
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
        hq_core::config::HqConfig::load_cached()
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

    /// Classify a tool call's taint provenance after verifying its arguments against real state.
    pub(super) fn tool_provenance(
        &self,
        tool_name: &str,
        args: &Value,
        vault_root: Option<&Path>,
    ) -> TaintProvenance {
        match tool_name {
            "github_read" => self.github_read_provenance(args),
            "vault_read" => self.vault_read_provenance(args, vault_root),
            "host_run" => self.host_run_provenance(args),
            "harness_session_logs" => self.harness_logs_provenance(args),
            _ => classify_source_provenance(tool_name),
        }
    }

    /// Provenance of a `github_read` call: `Internal` ONLY for verified allowlisted/granted repo
    /// internal metadata/CI actions or endpoints where `repo` and `endpoint` agree. Anything
    /// touching issues, PRs, comments, search, file contents, non-allowlisted repos, or
    /// disagreeing `repo`/`endpoint` fields fails closed to `External`.
    pub(super) fn github_read_provenance(&self, args: &Value) -> TaintProvenance {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        let explicit_repo = args
            .get("repo")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(r) = explicit_repo
            && !looks_like_repo_slug(r)
        {
            return TaintProvenance::External;
        }
        let endpoint_raw = args
            .get("endpoint")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let parsed_endpoint = match endpoint_raw {
            Some(ep) => match parse_repo_api_endpoint(ep) {
                Some(parsed) => Some(parsed),
                None => return TaintProvenance::External,
            },
            None => None,
        };

        // If both `repo` and `endpoint` are supplied, they must name the exact same repository.
        if let (Some(r), Some((ep_repo, _))) = (explicit_repo, &parsed_endpoint)
            && !r.eq_ignore_ascii_case(ep_repo)
        {
            return TaintProvenance::External;
        }

        match action {
            "repo_view" | "run_list" | "wait_ci" | "ci_failure_tail" => {
                let Some(repo) = explicit_repo else {
                    return TaintProvenance::External;
                };
                if self.repo_is_allowlisted_or_granted(repo) {
                    TaintProvenance::Internal
                } else {
                    TaintProvenance::External
                }
            }
            "api" => {
                let Some((ep_repo, subpath)) = parsed_endpoint else {
                    return TaintProvenance::External;
                };
                if !is_internal_github_api_subpath(&subpath) {
                    return TaintProvenance::External;
                }
                if self.repo_is_allowlisted_or_granted(&ep_repo) {
                    TaintProvenance::Internal
                } else {
                    TaintProvenance::External
                }
            }
            // pr_view, issue_view, pr_list, issue_list, pr_diff, release_list, search, file, or
            // unknown actions may carry third-party comment bodies or untrusted content.
            _ => TaintProvenance::External,
        }
    }

    /// Provenance of a `vault_read` call when the note was NOT already cleared as owner-only.
    ///
    /// A note with recorded internal-only provenance (`Human`, `Agent`, `Generated`, `System` —
    /// never `Imported` or `Unknown` in its current version or history) is `Internal`; unrecorded
    /// files, external imports, or missing DB/vault fail closed to `External`.
    fn vault_read_provenance(&self, args: &Value, vault_root: Option<&Path>) -> TaintProvenance {
        let (Some(db), Some(root)) = (self.db, vault_root) else {
            return TaintProvenance::External;
        };
        let Some(rel) = args.get("path").and_then(Value::as_str) else {
            return TaintProvenance::External;
        };
        let clean = rel.trim_start_matches("./");
        let plain = !clean.is_empty()
            && Path::new(clean)
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)));
        if !plain {
            return TaintProvenance::External;
        }
        let Ok(raw) = std::fs::read_to_string(root.join(clean)) else {
            return TaintProvenance::External;
        };
        let is_internal = db
            .with_conn(|c| hq_db::provenance::only_internal_sources(c, clean, &raw))
            .unwrap_or(false);
        if is_internal {
            TaintProvenance::Internal
        } else {
            TaintProvenance::External
        }
    }

    /// Provenance of a `host_run` call that was not already cleared as `Static` (`Clean`) or
    /// `local_look` (`Soft`).
    ///
    /// Only non-cloud workspace commands (`cargo test`, `git commit`, etc.) running in a verified
    /// allowlisted/granted repository are `Internal`; cloud reads, `gh` probes, sensitive commands,
    /// and commands in unverified folders fail closed to `External`.
    fn host_run_provenance(&self, args: &Value) -> TaintProvenance {
        if hq_tools::host_run::cloud_read(args) {
            return TaintProvenance::External;
        }
        if hq_tools::host_run::workspace_kind(args).is_none() {
            return TaintProvenance::External;
        }
        let Some(cwd) = args
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return TaintProvenance::External;
        };
        let Some(repo) = verified_cwd_repo(cwd, self.db, self.job_scope, Self::now()) else {
            return TaintProvenance::External;
        };
        if self.repo_is_allowlisted_or_granted(&repo) {
            TaintProvenance::Internal
        } else {
            TaintProvenance::External
        }
    }

    /// Provenance of a `harness_session_logs` call: `Internal` only when the target session has a
    /// recorded checkout on an allowlisted/granted repository and is running under the normal
    /// sandbox. Unknown sessions, unverified repos, or unsandboxed sessions fail closed to
    /// `External`.
    fn harness_logs_provenance(&self, args: &Value) -> TaintProvenance {
        let Some(db) = self.db else {
            return TaintProvenance::External;
        };
        let Some(session_id) = args
            .get("session_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return TaintProvenance::External;
        };
        let now = Self::now();
        if !matches!(
            hq_tools::harness_session::unsandboxed::in_force(db, session_id, now),
            Ok(None)
        ) {
            return TaintProvenance::External;
        }
        let Some(checkout) = db
            .with_conn(|c| hq_db::session_checkouts::get(c, session_id))
            .ok()
            .flatten()
        else {
            return TaintProvenance::External;
        };
        let Some(repo) = checkout.repo.as_deref().filter(|r| looks_like_repo_slug(r)) else {
            return TaintProvenance::External;
        };
        if self.repo_is_allowlisted_or_granted(repo) {
            TaintProvenance::Internal
        } else {
            TaintProvenance::External
        }
    }

    /// Whether `tool` with `args` is a sandboxed `harness_session_spawn` or
    /// `harness_session_resume` targeting a verified allowlisted/granted repo on an `hq/*`
    /// worktree branch (or detached review worktree) with normal sandbox and valid command policy,
    /// and chat taint is only from internal reads (or clean).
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
        let Some(repo) = launch_repo(tool, args, self.db, self.job_scope, Self::now()) else {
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
        // When the triggering event names a repository, the launch must target that same repo.
        if let Some(event_repo) = event.repo() {
            let actual_repo = launch_repo(tool, args, self.db, self.job_scope, Self::now())?;
            if !actual_repo.eq_ignore_ascii_case(event_repo) {
                return None;
            }
        }
        let key = event.round_key();
        let claim = match self.db {
            Some(db) => match hq_db::auto_fix_rounds::try_claim_round(
                db,
                &key,
                MAX_AUTO_FIX_ROUNDS,
                Self::now(),
            ) {
                Ok(res) => res,
                Err(e) => {
                    tracing::warn!(
                        key = %key,
                        error = %e,
                        "could not persist automated fix round cap"
                    );
                    return Some(Err(format!(
                        "Escalating to owner: could not verify the automated fix round cap for {} \
                         due to a database error. Wait for the owner's direction.",
                        event.label()
                    )));
                }
            },
            None => self.auto_fix_rounds.try_claim_round(&key),
        };
        match claim {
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
        let now = Self::now();
        let (repo, branch) = push_target(tool, args, Some(db), self.job_scope, event, now)?;
        if is_protected_branch(&branch, None) || !is_hq_branch(&branch) {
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
            now,
        ) {
            Some(Ok(()))
        } else {
            None
        }
    }
}

/// The provenance of a read once its reply is in. CI of an allowlisted repository is internal by its
/// arguments, but a run for a pull request from somebody else's fork holds that person's words: the
/// job names, the output of their tests. The reply says so (`has_outside_ci_text`).
pub(super) fn judged_by_reply(
    tool: &str,
    provenance: TaintProvenance,
    result: &anyhow::Result<hq_core::types::ToolResult>,
) -> TaintProvenance {
    if tool != "github_read" || provenance != TaintProvenance::Internal {
        return provenance;
    }
    let outside = |text: &str| hq_tools::github::has_outside_ci_text(text);
    let external = match result {
        Ok(reply) => reply.content.iter().any(|c| outside(&c.text)),
        Err(_) => false,
    };
    if external {
        TaintProvenance::External
    } else {
        provenance
    }
}

/// Parse a GitHub API `repos/<owner>/<name>[/<subpath>]` endpoint into `(owner/name, subpath)`.
/// Rejects path traversal, whitespace/control characters, and non-`repos/` paths.
fn parse_repo_api_endpoint(endpoint: &str) -> Option<(String, String)> {
    let trimmed = endpoint.trim().trim_start_matches('/');
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let path_only = trimmed.split('?').next().unwrap_or(trimmed);
    let mut parts = path_only.split('/');
    let first = parts.next()?;
    if !first.eq_ignore_ascii_case("repos") {
        return None;
    }
    let owner = parts.next()?.trim();
    let name = parts.next()?.trim();
    let slug = format!("{owner}/{name}");
    if !looks_like_repo_slug(&slug) {
        return None;
    }
    let subpath = parts.collect::<Vec<_>>().join("/");
    Some((slug, subpath))
}

/// Whether a `repos/<owner>/<name>/<subpath>` REST endpoint reads only internal repository
/// metadata or CI status/logs (never third-party issue/PR/commit comments, discussions, or
/// arbitrary file contents).
fn is_internal_github_api_subpath(subpath: &str) -> bool {
    let clean = subpath.trim_matches('/');
    if clean.is_empty() {
        // `repos/<owner>/<name>` repository metadata.
        return true;
    }
    let lower = clean.to_ascii_lowercase();
    let segments: Vec<&str> = lower.split('/').collect();
    // Anything touching issues, PRs or comments (including `commits/<sha>/pulls`) carries
    // third-party text.
    if segments
        .iter()
        .any(|s| matches!(*s, "pulls" | "issues" | "comments"))
    {
        return false;
    }
    match segments.as_slice() {
        // A raw log and a run's job names say nothing about whose change ran, and may be a fork's:
        // `ci_failure_tail` reads them with that answer.
        ["actions", .., "logs" | "jobs"] | ["actions", "jobs", ..] => false,
        ["actions", ..] | ["branches", ..] => true,
        ["commits", r, "status" | "check-runs" | "check-suites"] => !r.is_empty(),
        ["git", "refs" | "ref", ..] => true,
        _ => false,
    }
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

fn is_safe_git_ref(r: &str) -> bool {
    let r = r.trim();
    !r.is_empty()
        && !r.starts_with('-')
        && !r.contains("..")
        && !r.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Resolve the `owner/name` slug of a local git checkout (or linked worktree) at `cwd` by reading
/// its `.git/config` `remote.origin.url` directly without executing any git hooks or subprocesses.
/// Returns `None` if `cwd` is not a git repository, has no `origin` remote, or has multiple
/// `origin` URLs.
pub(super) fn resolve_local_git_origin_repo(cwd: &str) -> Option<String> {
    let config_path = find_git_config_path(Path::new(cwd))?;
    let contents = std::fs::read_to_string(config_path).ok()?;
    let url = parse_single_origin_url(&contents)?;
    repo_slug_of_url(&url)
}

fn find_git_config_path(start: &Path) -> Option<PathBuf> {
    let mut dir = start;
    loop {
        let dot_git = dir.join(".git");
        if dot_git.is_dir() {
            let cfg = dot_git.join("config");
            return cfg.is_file().then_some(cfg);
        }
        if dot_git.is_file() {
            // Linked worktree: `.git` contains `gitdir: <path>`.
            let raw = std::fs::read_to_string(&dot_git).ok()?;
            let gitdir_str = raw
                .lines()
                .find_map(|l| l.trim().strip_prefix("gitdir:"))?
                .trim();
            let gitdir = if Path::new(gitdir_str).is_absolute() {
                PathBuf::from(gitdir_str)
            } else {
                dir.join(gitdir_str)
            };
            let commondir_file = gitdir.join("commondir");
            if let Ok(common_raw) = std::fs::read_to_string(&commondir_file) {
                let common_rel = common_raw.trim();
                let common = if Path::new(common_rel).is_absolute() {
                    PathBuf::from(common_rel)
                } else {
                    gitdir.join(common_rel)
                };
                let cfg = common.join("config");
                if cfg.is_file() {
                    return Some(cfg);
                }
            }
            let cfg = gitdir.join("config");
            return cfg.is_file().then_some(cfg);
        }
        dir = dir.parent()?;
    }
}

fn parse_single_origin_url(config: &str) -> Option<String> {
    let mut in_origin = false;
    let mut found: Option<String> = None;
    for raw_line in config.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let header = &line[1..line.len() - 1].trim();
            in_origin = header.eq_ignore_ascii_case(r#"remote "origin""#);
            continue;
        }
        if in_origin
            && let Some((key, val)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("url")
        {
            let url = val.trim().trim_matches('"').to_string();
            if url.is_empty() || found.is_some() {
                return None;
            }
            found = Some(url);
        }
    }
    found
}

fn paths_match(a: &str, b: &str) -> bool {
    let a = a.trim().trim_end_matches('/');
    let b = b.trim().trim_end_matches('/');
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// Verify the repository slug for `cwd` against real local git state (`.git/config` origin URL)
/// or an active job card whose folder matches `cwd`. Never trusts model-supplied `repo` alone.
fn verified_cwd_repo(
    cwd: &str,
    db: Option<&Database>,
    job_scope: Option<&str>,
    now: i64,
) -> Option<String> {
    let cwd = cwd.trim();
    if cwd.is_empty() {
        return None;
    }
    let local_origin = resolve_local_git_origin_repo(cwd);
    let card_repo = db
        .zip(job_scope)
        .and_then(|(db, scope)| {
            hq_db::job_cards::active_for_scope(db, scope, now)
                .ok()
                .flatten()
        })
        .filter(|card| paths_match(cwd, &card.folder) && looks_like_repo_slug(&card.repo))
        .map(|card| card.repo);

    match (local_origin, card_repo) {
        (Some(local), Some(card)) => {
            if local.eq_ignore_ascii_case(&card) {
                Some(local)
            } else {
                None
            }
        }
        (Some(local), None) => Some(local),
        (None, Some(card)) => {
            // Only accept a card's folder when the folder isn't a conflicting local git repo.
            if Path::new(cwd).exists() {
                // Local path exists but has no valid git origin -> do not trust.
                return None;
            }
            Some(card)
        }
        (None, None) => None,
    }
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
    let configured = hq_core::config::HqConfig::load_cached()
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

/// Resolve and verify the repository targeted by a `harness_session_spawn` or
/// `harness_session_resume` call against real local/DB state rather than trusting model-supplied
/// `repo` blindly.
fn launch_repo(
    tool: &str,
    args: &Value,
    db: Option<&Database>,
    job_scope: Option<&str>,
    now: i64,
) -> Option<String> {
    let claimed_repo = args
        .get("repo")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(r) = claimed_repo
        && !looks_like_repo_slug(r)
    {
        return None;
    }

    if tool == "harness_session_resume" {
        let db = db?;
        let session_id = args
            .get("session_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let checkout = db
            .with_conn(|c| hq_db::session_checkouts::get(c, session_id))
            .ok()
            .flatten()?;
        let recorded_repo = checkout
            .repo
            .as_deref()
            .filter(|r| looks_like_repo_slug(r))?;
        if let Some(claimed) = claimed_repo
            && !claimed.eq_ignore_ascii_case(recorded_repo)
        {
            return None;
        }
        if let Some(cwd) = args
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && !paths_match(cwd, &checkout.folder)
        {
            return None;
        }
        return Some(recorded_repo.to_string());
    }

    if tool == "harness_session_spawn" {
        let cwd = args
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if hq_tools::harness_session::job_card::requested(args) {
            let (db, scope) = (db?, job_scope?);
            let card = hq_db::job_cards::active_for_scope(db, scope, now)
                .ok()
                .flatten()?;
            if !looks_like_repo_slug(&card.repo) {
                return None;
            }
            if let Some(cwd) = cwd {
                if !paths_match(cwd, &card.folder) {
                    return None;
                }
                if let Some(local) = resolve_local_git_origin_repo(cwd)
                    && !local.eq_ignore_ascii_case(&card.repo)
                {
                    return None;
                }
            }
            if let Some(claimed) = claimed_repo
                && !claimed.eq_ignore_ascii_case(&card.repo)
            {
                return None;
            }
            return Some(card.repo);
        }

        let cwd = cwd?;
        let verified = verified_cwd_repo(cwd, db, job_scope, now)?;
        if let Some(claimed) = claimed_repo
            && !claimed.eq_ignore_ascii_case(&verified)
        {
            return None;
        }
        return Some(verified);
    }

    None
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
        let branch = wt
            .get("branch")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let detached = wt
            .get("detached")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let from = wt
            .get("from")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let base = wt
            .get("base")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let target = wt
            .get("target")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        match (branch, detached) {
            (Some(branch), None) => {
                if is_protected_branch(branch, None) || !is_hq_branch(branch) {
                    return false;
                }
                if let Some(f) = from
                    && !is_safe_git_ref(f)
                {
                    return false;
                }
                if let Some(b) = base
                    && !is_safe_git_ref(b)
                {
                    return false;
                }
                if let Some(t) = target
                    && (is_protected_branch(t, None) || !is_hq_branch(t) || t != branch)
                {
                    return false;
                }
                return true;
            }
            (None, Some(detached)) => {
                return review
                    && from.is_none()
                    && base.is_none()
                    && target.is_none()
                    && is_safe_git_ref(detached);
            }
            _ => return false,
        }
    }
    // A job_card spawn forces the card's own hq/* worktree branch.
    if tool == "harness_session_spawn"
        && hq_tools::harness_session::job_card::requested(args)
        && let (Some(db), Some(scope)) = (db, job_scope)
        && let Some(card) = hq_db::job_cards::active_for_scope(db, scope, now)
            .ok()
            .flatten()
    {
        return !is_protected_branch(&card.branch, None) && is_hq_branch(&card.branch);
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
            return !is_protected_branch(branch, None) && is_hq_branch(branch);
        }
        if let Some(detached) = checkout.detached.as_deref().map(str::trim) {
            return review && is_safe_git_ref(detached);
        }
    }
    false
}

pub(super) fn is_push_tool(tool: &str, args: &Value) -> bool {
    tool == "github_write"
        || (tool == hq_tools::host_run::TOOL && hq_tools::host_run::is_hq_push(args))
}

fn push_target(
    tool: &str,
    args: &Value,
    db: Option<&Database>,
    job_scope: Option<&str>,
    event: &InternalRepoEvent,
    now: i64,
) -> Option<(String, String)> {
    if tool == "github_write" {
        let repo = args
            .get("repo")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| looks_like_repo_slug(s))?
            .to_string();
        if let Some(event_repo) = event.repo()
            && !repo.eq_ignore_ascii_case(event_repo)
        {
            return None;
        }
        // Validate and normalize with the exact same function `github_write` uses.
        let branch = hq_tools::github::resolved_write_branch(args).ok()?;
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
        let cwd = args
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let verified_repo = verified_cwd_repo(cwd, db, job_scope, now)?;
        if let Some(claimed) = args
            .get("repo")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && !claimed.eq_ignore_ascii_case(&verified_repo)
        {
            return None;
        }
        if let Some(event_repo) = event.repo()
            && !verified_repo.eq_ignore_ascii_case(event_repo)
        {
            return None;
        }
        return Some((verified_repo, branch));
    }
    None
}

#[cfg(test)]
#[path = "fleet_s1_tests.rs"]
mod tests;
