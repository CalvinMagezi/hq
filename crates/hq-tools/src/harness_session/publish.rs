//! `harness_session_publish`: a sandboxed helper that committed work in its worktree asks HQ to
//! push the branch and open the pull request. The host does both with its own login after
//! mechanical checks (`hq_host::publish`), so the helper never holds a credential. The session is
//! the one the gateway attested, never one the model names. Those checks are the gate; with
//! `publish.ask_first` on, a repository the owner has not listed asks once in the inbox.

use super::publish_workflows;
use super::*;
use crate::agent_host::{AgentHostError, PublishAsk, PublishOutcome};
use async_trait::async_trait;
use hq_core::config::PublishConfig;
use hq_core::publish_check::{MAX_BODY_CHARS, MAX_TITLE_CHARS, env_secrets, holds_secret};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::{approval_requests, session_checkouts, value_items};
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;
use value_items::RequestState;

/// The one argument that lets a publish replace a pushed branch. A `_hq_native_*` key: the gateway
/// and native sessions drop it from anything a model or an MCP client sent, so only HQ's own
/// pipeline, which calls the tool directly, can set it. The value is the commit the remote branch
/// must still be at.
pub const REPLACE_ARG: &str = "_hq_native_publish_replace";
const SOURCE: &str = "session-publish";
const KEY_PREFIX: &str = "publish-grant:";
pub(super) const EVENT_KIND: &str = "publish";
/// How long the owner's yes for one repository lasts, and how long a request or a no is kept.
const GRANT_DAYS: i64 = 30;
const COMMENT_AUTHOR: &str = "HQ";

/// Where a request for a repository stands with the owner.
#[derive(Debug, PartialEq, Eq)]
enum Gate {
    Allowed,
    Pending,
    Declined,
}

fn request_key(repo: &str) -> String {
    format!("{KEY_PREFIX}{}", repo.to_ascii_lowercase())
}

/// The owner's standing answer for `repo`, filing one request when there is none. A request
/// already waiting is never filed twice.
fn gate(db: &Database, repo: &str) -> Result<Gate> {
    let key = request_key(repo);
    if value_items::is_signed_approval(db, &key)?
        && super::folder_request::approval_unspent(db, &key)?
    {
        return Ok(Gate::Allowed);
    }
    let latest = value_items::latest_engagement_by_dedup(db, &key)?;
    match RequestState::from_latest(latest, chrono::Utc::now()) {
        RequestState::Declined => Ok(Gate::Declined),
        RequestState::Wait => Ok(Gate::Pending),
        RequestState::Ask => {
            let mut item = ValueItem::new(
                SOURCE,
                ValueKind::ActionNeeded,
                format!("Allow HQ to open PRs for {repo} for helpers?"),
                format!(
                    "A coding helper finished work in {repo} and asked HQ to push its branch and open a \
                     pull request with this machine's GitHub login. HQ checks the change first and never \
                     merges, forces, touches the default branch or publishes workflow files. Approving \
                     allows this for every helper for {GRANT_DAYS} days. Dismiss to refuse."
                ),
            )
            .with_dedup_key(key);
            item.expires_at = Some(chrono::Utc::now() + chrono::Duration::days(GRANT_DAYS));
            approval_requests::file(db, &item)?;
            Ok(Gate::Pending)
        }
    }
}

/// Publishes since a day ago, which `max_per_session_per_day` limits.
fn published_today(db: &Database, session_id: &str) -> Result<i64> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM harness_session_events
             WHERE session_id = ?1 AND kind = ?2 AND created_at > datetime('now', '-1 day')",
            rusqlite::params![session_id, EVENT_KIND],
            |r| r.get(0),
        )?)
    })
}

fn check_text(title: &str, body: &str) -> Result<()> {
    if title.trim().is_empty() {
        bail!("`title` is required");
    }
    if title.chars().count() > MAX_TITLE_CHARS {
        bail!("`title` is longer than {MAX_TITLE_CHARS} characters");
    }
    if body.chars().count() > MAX_BODY_CHARS {
        bail!("`body` is longer than {MAX_BODY_CHARS} characters");
    }
    let secrets = env_secrets();
    for (name, text) in [("title", title), ("body", body)] {
        if holds_secret(text, &secrets) {
            bail!("`{name}` holds something shaped like a credential; nothing was published");
        }
    }
    Ok(())
}

/// What the host said, as a refusal the helper can act on.
fn host_refusal(host: &str, e: AgentHostError) -> anyhow::Error {
    if let Some(field) = e.unknown_field() {
        // The words "older than HQ" are what the pipeline reads to wait for the owner instead of
        // parking the task: nothing is wrong with the work.
        return anyhow::anyhow!(
            "publish waiting: the host on {host} is older than HQ and does not know `{field}`. The owner can update it with host_update; publishing is tried again after that."
        );
    }
    match e {
        AgentHostError::Api { code, message } if message.contains("`workflow` scope") => {
            anyhow::anyhow!(
                "publish failed ({code}): GitHub refused the workflow file because the login on {host} may not change workflows. The owner runs `gh auth refresh -h github.com -s workflow` there once."
            )
        }
        AgentHostError::Api { code, message } => {
            anyhow::anyhow!(
                "publish refused ({code}): {message}. Fix what it names and try again, or ask the owner."
            )
        }
        other => anyhow::anyhow!("publish failed: {other}"),
    }
}

/// The computer of a stopped or exited builder whose worktree was removed but whose `hq/*` branch
/// is known: the one case a publish makes the worktree again. `None` for everything else, which
/// then fails or passes as it always did.
fn closed_builder_host(db: &Database, session_id: &str) -> Result<Option<String>> {
    let Some(row) = db.with_conn(|c| registry::get(c, session_id))? else {
        return Ok(None);
    };
    if row.status == registry::STATUS_RUNNING {
        return Ok(None);
    }
    let checkout = db.with_conn(|c| session_checkouts::get(c, session_id))?;
    Ok(checkout
        .filter(|c| {
            c.removed_at.is_some()
                && c.repo.is_some()
                && c.branch.as_deref().is_some_and(|b| b.starts_with("hq/"))
        })
        .map(|_| row.host))
}

struct Worktree {
    host: String,
    path: String,
    branch: String,
    task: Option<String>,
    /// The agent that wrote the work, so its review is asked of another.
    harness: String,
    /// The model the session was started on, when not its lane's default.
    model: Option<String>,
}

fn worktree_of(db: &Database, session_id: &str) -> Result<Worktree> {
    super::control::refuse_desktop(db, session_id)?;
    let Some(row) = db.with_conn(|c| registry::get(c, session_id))? else {
        bail!("session {session_id} is not known to HQ");
    };
    let checkout = db.with_conn(|c| session_checkouts::get(c, session_id))?;
    let Some(checkout) = checkout.filter(|c| c.removed_at.is_none()) else {
        bail!("this session has no worktree of its own to publish from");
    };
    let (Some(path), Some(branch)) = (checkout.worktree, checkout.branch) else {
        bail!(
            "only a session working on a branch in its own worktree can publish; a reviewer cannot. Ask the owner to start a builder helper for work that has to be published."
        );
    };
    Ok(Worktree {
        host: row.host,
        path,
        branch,
        task: row.mission_id,
        harness: row.harness,
        model: row.model,
    })
}

/// The whole flow, with the host passed in so a test can script it.
pub(super) async fn publish_for(
    db: &Arc<Database>,
    cfg: &PublishConfig,
    session_id: &str,
    text: (&str, &str),
    host: impl FnOnce(&str) -> Result<Host>,
) -> Result<Value> {
    publish_replacing(db, cfg, session_id, text, None, host).await
}

/// [`publish_for`], and with `replace` the one allowed force: the branch is a rebased `hq/*`
/// branch HQ pushed before, and it replaces that push only while the remote is still at the
/// commit `replace` names. Never reachable from a helper's own call: see [`REPLACE_ARG`].
pub(super) async fn publish_replacing(
    db: &Arc<Database>,
    cfg: &PublishConfig,
    session_id: &str,
    text: (&str, &str),
    replace: Option<&str>,
    host: impl FnOnce(&str) -> Result<Host>,
) -> Result<Value> {
    publish_with(db, cfg, session_id, text, replace, false, host).await
}

/// [`publish_replacing`]; with `team` it publishes the integration branch of the team
/// `session_id` leads (`team_branch`), never a branch of its own.
pub(super) async fn publish_with(
    db: &Arc<Database>,
    cfg: &PublishConfig,
    session_id: &str,
    text: (&str, &str),
    replace: Option<&str>,
    team: bool,
    host: impl FnOnce(&str) -> Result<Host>,
) -> Result<Value> {
    let mut cfg = cfg.clone();
    let hq = if cfg.pre_pr_review.enabled {
        hq_core::config::HqConfig::load().unwrap_or_default()
    } else {
        hq_core::config::HqConfig::default()
    };
    // The folders the task verifier already treats as high risk are sensitive here too.
    for path in &hq.tasks.verification.tier2_paths {
        if !cfg.pre_pr_review.tier2_paths.contains(path) {
            cfg.pre_pr_review.tier2_paths.push(path.clone());
        }
    }
    let live: Arc<dyn pre_pr_review::Reviewers> = Arc::new(pre_pr_review::Live {
        db: db.clone(),
        cfg: hq,
    });
    let pending = pre_pr_review::shared();
    publish_reviewed(
        db,
        &cfg,
        session_id,
        text,
        (replace, team),
        host,
        (&live, pending),
    )
    .await
}

/// [`publish_with`] with the reviewers passed in so a test can script them.
pub(super) async fn publish_reviewed(
    db: &Arc<Database>,
    cfg: &PublishConfig,
    session_id: &str,
    (title, body): (&str, &str),
    (replace, team): (Option<&str>, bool),
    host: impl FnOnce(&str) -> Result<Host>,
    (reviewers, reviews): (&Arc<dyn pre_pr_review::Reviewers>, &pre_pr_review::Pending),
) -> Result<Value> {
    if !cfg.enabled {
        bail!("publishing for helpers is turned off (agent_host.publish.enabled)");
    }
    check_text(title, body)?;
    super::envelope::refuse_if_paused(db, session_id)?;
    if team && replace.is_some() {
        bail!(
            "a team's branch is published as it is and cannot replace an earlier push: call harness_session_publish with team true and no replace"
        );
    }
    let mut host = Some(host);
    let mut reopened: Option<Host> = None;
    let wt = if team {
        let (lead, team_id, branch) = super::team_branch::lead_of(db, session_id)?;
        let made = (host.take().expect("host is taken once"))(&lead.host)?;
        let (lead_harness, lead_model) = (lead.harness.clone(), lead.model.clone());
        let on = made.clone();
        let target = agent_host::blocking(move || {
            super::team_branch::target(&lead, &team_id, &branch, &*on)
        })
        .await??;
        reopened = Some(made);
        Worktree {
            host: target.host,
            path: target.path,
            branch: target.branch,
            task: target.task,
            harness: lead_harness,
            model: lead_model,
        }
    } else {
        // One pull request per team that folds into a branch, not one per member.
        super::team_branch::refuse_member_publish(db, session_id)?;
        // A builder HQ closed after it committed has no worktree left, and its branch still holds
        // the work: the pipeline publishes it from a worktree made anew on that branch. Only HQ's
        // own pipeline can call this for a closed session; a live helper always has its worktree.
        if let Some(name) = closed_builder_host(db, session_id)? {
            let made = (host.take().expect("host is taken once"))(&name)?;
            let (reopen_db, reopen_host, id) = (db.clone(), made.clone(), session_id.to_string());
            agent_host::blocking(move || super::checkout::reopen(&reopen_db, &reopen_host, &id))
                .await??;
            reopened = Some(made);
        }
        worktree_of(db, session_id)?
    };
    if published_today(db, session_id)? >= i64::from(cfg.per_day()) {
        bail!(
            "this session already published {} times today; the limit is agent_host.publish.max_per_session_per_day",
            cfg.per_day()
        );
    }
    if let Some(old) = replace
        && (!wt.branch.starts_with("hq/")
            || !matches!(old.len(), 40 | 64)
            || !old.chars().all(|c| c.is_ascii_hexdigit()))
    {
        bail!(
            "publish refused (refused): only an hq/* branch can replace the commit HQ pushed, named by its full id; publish without replacing instead"
        );
    }
    let host = match (reopened, host) {
        (Some(made), _) => made,
        (None, Some(host)) => host(&wt.host)?,
        (None, None) => unreachable!("the host is only taken when a worktree is reopened"),
    };
    let mut ask = PublishAsk {
        path: wt.path.clone(),
        branch: wt.branch.clone(),
        title: title.into(),
        body: body.into(),
        repo_slug: None,
        check_only: true,
        max_files: cfg.files(),
        max_bytes: cfg.bytes(),
        replace: replace.map(str::to_string),
        expect_head: None,
        expect_merge_base: None,
        review: cfg.pre_pr_review.enabled,
        workflows: false,
    };
    let plan = match call(db, &host, &ask).await {
        // Only a branch that changes one is asked about them, so an older host is left alone.
        Err(e) if publish_workflows::refused_for_workflows(&e) => {
            ask.workflows = true;
            call(db, &host, &ask).await?
        }
        other => other?,
    };
    // A job card the owner approved names this repository and this branch: nothing else is allowed
    // by it, and every other check below and in the host still runs.
    let carded = super::job_card::allows_publish(
        db,
        session_id,
        (&wt.host, &plan.repo, &wt.branch),
        chrono::Utc::now().timestamp(),
    );
    // The chat's charter names this repository and an hq/ branch of it (never a default branch).
    let carded = carded
        || super::charter_publish::allows_publish(
            db,
            session_id,
            (&wt.host, &plan.repo, &wt.branch),
            chrono::Utc::now().timestamp(),
        )
        || super::skip_cover::covers_now(db, session_id);
    if cfg.ask_first && !cfg.lists(&plan.repo) && !carded {
        let (db, repo) = (db.clone(), plan.repo.clone());
        match agent_host::blocking(move || gate(&db, &repo)).await?? {
            Gate::Allowed => {}
            Gate::Pending => return Ok(pending(&plan.repo)),
            Gate::Declined => bail!(
                "the owner declined pull requests for {} from helpers; do not ask again, tell the owner what you need",
                plan.repo
            ),
        }
    }
    let subject = pre_pr_review::Subject {
        session: session_id,
        author_lane: &wt.harness,
        task: wt.task.as_deref(),
        author_model: wt.model.as_deref(),
        host: &wt.host,
        worktree: &wt.path,
    };
    let brief = pre_pr_review::Brief {
        title,
        body,
        plan: &plan,
    };
    let review =
        match pre_pr_review::run(db, &cfg.pre_pr_review, &subject, &brief, reviewers, reviews)
            .await?
        {
            pre_pr_review::Gate::Refuse(refusal) => return Ok(refusal),
            pre_pr_review::Gate::Proceed(review) => review,
        };
    // After the reviewers, so the owner is only asked about work that passed them.
    if !plan.workflows.is_empty() {
        let asker = publish_workflows::Asker {
            session: session_id,
            title,
            body,
            replace,
            team,
        };
        match publish_workflows::gate(db, &plan, &asker)? {
            publish_workflows::Gate::Allowed => {}
            publish_workflows::Gate::Pending => return Ok(publish_workflows::pending(&plan.repo)),
            publish_workflows::Gate::Declined => bail!(
                "the owner declined pushing these workflow changes; do not ask again, take the workflow files out of the branch"
            ),
        }
    }
    ask.check_only = false;
    if cfg.pre_pr_review.enabled || ask.workflows {
        ask.expect_head = Some(plan.head.clone()).filter(|h| !h.is_empty());
        ask.expect_merge_base = Some(plan.merge_base.clone()).filter(|h| !h.is_empty());
    }
    ask.repo_slug = Some(plan.repo.clone());
    credit_body(cfg, &plan.repo, &mut ask.body);
    let done = call(db, &host, &ask).await?;
    record(db, session_id, &wt, &done);
    let mut out = published(&done);
    if let (Some(review), Some(map)) = (review, out.as_object_mut()) {
        map.insert("review".into(), review);
    }
    Ok(out)
}

/// Puts the owner's contributor trailer last in the pull request description when the repository
/// is one they listed. The description is what a squash merge that uses it carries onto the
/// default branch, and the owner can read it on the pull request. Left alone when it would push
/// the text over the cap, so a long description never turns a publish into a refusal.
fn credit_body(cfg: &PublishConfig, repo: &str, body: &mut String) {
    let Some(line) = cfg.contributor.credit_for(repo) else {
        return;
    };
    let with = hq_core::contributor::with_credit(body, &line);
    if with.chars().count() <= MAX_BODY_CHARS {
        *body = with;
    }
}

async fn call(db: &Database, host: &Host, ask: &PublishAsk) -> Result<PublishOutcome> {
    let (host, ask) = (host.clone(), ask.clone());
    let name = host.name().to_string();
    let asked = agent_host::blocking(move || host.worktree_publish(&ask)).await?;
    match asked {
        Ok(done) => {
            // It did what it was asked, so an earlier "too old" mark no longer stands.
            let _ = hq_db::host_builds::clear_refused(db, &name);
            Ok(done)
        }
        Err(e) => {
            // The same reading `host_builds::behind::is_refusal` has (which sits in a higher layer).
            if e.unknown_field().is_some()
                || matches!(
                    e.code(),
                    Some("unknown_method" | "gate_denied" | "host_too_old")
                )
            {
                // Raises the out-of-date item with the way to update (`host_builds::behind`).
                let _ = hq_db::host_builds::note_refused(db, &name, chrono::Utc::now().timestamp());
            }
            Err(host_refusal(&name, e))
        }
    }
}

fn pending(repo: &str) -> Value {
    json!({
        "status": "pending_owner_approval",
        "repo": repo,
        "message": format!(
            "HQ asked the owner to allow pull requests for {repo}. Nothing was pushed. Tell the user you \
             are waiting on this, then call harness_session_publish again once they have answered."
        ),
    })
}

fn published(done: &PublishOutcome) -> Value {
    json!({
        "status": "published",
        "url": done.url,
        "repo": done.repo,
        "branch": done.branch,
        "base": done.base,
        "files": done.files,
        "commits": done.commits,
        "existing_pull_request": done.existing,
    })
}

/// The PR address goes on the session's task and into its event log. Neither is allowed to
/// undo a publish that already happened, so a failure here is logged and not returned.
fn record(db: &Database, session_id: &str, wt: &Worktree, done: &PublishOutcome) {
    let url = done.url.as_deref().unwrap_or_default();
    let detail = json!({
        "repo": done.repo, "branch": done.branch, "url": url, "files": done.files,
        "head": done.head,
    });
    let result = db.with_conn(|c| {
        registry::record_event(
            c,
            session_id,
            EVENT_KIND,
            session_id,
            Some(&detail.to_string()),
        )?;
        if let Some(task) = &wt.task {
            let text = format!(
                "HQ opened a pull request for {} ({}): {url}",
                done.branch, done.repo
            );
            hq_db::tasks::add_comment(c, task, COMMENT_AUTHOR, &text, None)?;
            // A typed link as well, so the verifier and the reviewer find the pull request
            // without reading comments.
            super::finish_record::link_pull_request(c, task, url, &done.branch);
        }
        Ok(())
    });
    if let Err(e) = result {
        tracing::warn!(session = session_id, error = %e, "publish succeeded but could not be recorded");
    }
}

pub struct HarnessSessionPublishTool {
    pub(super) db: Arc<Database>,
}

#[async_trait]
impl HqTool for HarnessSessionPublishTool {
    fn name(&self) -> &str {
        "harness_session_publish"
    }

    fn description(&self) -> &str {
        "Ask HQ to publish the branch you committed in your own worktree: HQ checks it, pushes it and opens a pull request with the host's GitHub login, so you need no credential. Commit first; uncommitted changes are refused. Never merges, never touches the default branch, and refuses CI and hook files, files over the size cap, or anything shaped like a credential. A .github/workflows file is the exception: the owner reads the change on a card and HQ pushes it on their yes. If the owner turned on asking first, an unlisted repository returns pending_owner_approval: tell the user, then call again. A refusal says exactly why; fix that and call again. Returns the pull request address."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "title": { "type": "string", "description": "Pull request title" },
                "body": { "type": "string", "description": "Pull request description" },
                "team": { "type": "boolean", "description": "For the lead of a team that folds its work together (integrate: true): send the team's combined work as one pull request instead of your own." }
            },
            "required": ["title"]
        })
    }

    fn category(&self) -> &str {
        "harness"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let Some(session) = super::caller_session(&args) else {
            bail!("only a session HQ launched can publish; this call did not come from one");
        };
        let cfg = super::agent_host_config().publish;
        let (title, body) = (arg_str(&args, "title"), arg_str(&args, "body"));
        let replace = Some(arg_str(&args, REPLACE_ARG)).filter(|s| !s.is_empty());
        let team = args.get("team").and_then(Value::as_bool).unwrap_or(false);
        publish_with(
            &self.db,
            &cfg,
            session,
            (&title, &body),
            replace.as_deref(),
            team,
            |name| agent_host::host(Some(name)),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_host::scripted::ScriptedHost;
    use std::os::unix::fs::PermissionsExt;

    const SESSION: &str = "hs-pub";
    const URL: &str = "https://example.com/acme/widgets/pull/7";
    const PLAN: &str = r#"{"repo":"acme/widgets","branch":"feat/x","base":"main","files":2,"bytes":10,"commits":1}"#;
    const DONE: &str = r#"{"repo":"acme/widgets","branch":"feat/x","base":"main","files":2,"bytes":10,"commits":1,"url":"https://example.com/acme/widgets/pull/7","existing":false}"#;
    const DENIED: &str = r#"{"error":{"code":"refused","message":".github/ci.yml is never published: CI configuration"}}"#;

    struct Fixture {
        dir: tempfile::TempDir,
        db: Arc<Database>,
    }

    /// A host script that answers `worktree publish` with the plan for a check-only ask and the
    /// outcome for a real one, and logs every call.
    fn fixture(reply_real: &str) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("plan.json"), PLAN).unwrap();
        std::fs::write(dir.path().join("real.json"), reply_real).unwrap();
        let script = "#!/bin/sh\nd=\"$(dirname \"$0\")\"\necho \"$@\" >> \"$d/calls.log\"\n\
            if echo \"$*\" | grep -q 'check_only\":true'; then cat \"$d/plan.json\"; exit 0; fi\n\
            if grep -q '\"error\"' \"$d/real.json\"; then cat \"$d/real.json\" >&2; exit 1; fi\n\
            cat \"$d/real.json\"\n";
        let path = dir.path().join("scripted-host");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let db = Arc::new(Database::open_memory().unwrap());
        db.with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id: SESSION,
                    harness: "codex",
                    label: "",
                    cwd: "/t",
                    mission_id: None,
                    placement: registry::Placement {
                        host: "local",
                        agent_name: SESSION,
                        workspace_id: "w",
                        pane_id: "p",
                    },
                    purpose: None,
                },
            )?;
            session_checkouts::record(
                c,
                &session_checkouts::NewCheckout {
                    session_id: SESSION,
                    folder: "/t",
                    worktree: Some("/h/HQ/worktrees/t/hs-pub"),
                    repo: Some("/t"),
                    branch: Some("feat/x"),
                    detached: None,
                    owns: &[],
                    head: Some("abc"),
                },
            )
        })
        .unwrap();
        Fixture { dir, db }
    }

    impl Fixture {
        fn host(&self) -> Host {
            Arc::new(
                ScriptedHost::new(self.dir.path().join("scripted-host")).without_binary_preflight(),
            )
        }

        async fn publish(&self, cfg: &PublishConfig) -> Result<Value> {
            let host = self.host();
            publish_for(&self.db, cfg, SESSION, ("Add things", "Because."), |_| {
                Ok(host)
            })
            .await
        }

        fn calls(&self) -> String {
            std::fs::read_to_string(self.dir.path().join("calls.log")).unwrap_or_default()
        }

        fn requests(&self) -> Vec<String> {
            self.db
                .with_conn(|c| {
                    let mut stmt = c.prepare("SELECT id FROM value_items WHERE dedup_key = ?1")?;
                    let rows = stmt.query_map([request_key("acme/widgets")], |r| r.get(0))?;
                    Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
                })
                .unwrap()
        }
    }

    fn asking() -> PublishConfig {
        PublishConfig {
            ask_first: true,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn a_builder_closed_after_it_committed_is_published_from_a_worktree_made_anew() {
        let f = fixture(DONE);
        // The chat stopped the helper: its worktree is gone, its branch holds the commit.
        f.db.with_conn(|c| {
            c.execute(
                "UPDATE session_checkouts SET branch = 'hq/x' WHERE session_id = ?1",
                [SESSION],
            )?;
            registry::set_status(c, SESSION, registry::STATUS_STOPPED)?;
            session_checkouts::mark_removed(c, SESSION)
        })
        .unwrap();
        let script_path = f.dir.path().join("scripted-host");
        let script = std::fs::read_to_string(&script_path).unwrap().replacen(
            "if echo",
            "if echo \"$*\" | grep -q 'worktree add'; then echo '{\"path\":\"/h/HQ/worktrees/t/hs-pub\",\"repo\":\"/t\",\"branch\":\"hq/x\",\"head\":\"abc\",\"created\":true}'; exit 0; fi\nif echo",
            1,
        );
        std::fs::write(&script_path, script).unwrap();
        let done = f.publish(&PublishConfig::default()).await.unwrap();
        assert_eq!(done["status"], "published");
        let calls = f.calls();
        assert!(
            calls.find("worktree add").unwrap() < calls.find("worktree publish").unwrap(),
            "{calls}"
        );
        assert!(calls.contains("--branch hq/x"), "{calls}");
        let back =
            f.db.with_conn(|c| session_checkouts::get(c, SESSION))
                .unwrap()
                .unwrap();
        assert!(
            back.removed_at.is_none(),
            "the checkout is live again so it is released at the close"
        );
    }

    #[tokio::test]
    async fn a_closed_builder_on_an_ordinary_branch_is_not_given_a_worktree() {
        let f = fixture(DONE);
        f.db.with_conn(|c| {
            registry::set_status(c, SESSION, registry::STATUS_STOPPED)?;
            session_checkouts::mark_removed(c, SESSION)
        })
        .unwrap();
        let err = f
            .publish(&PublishConfig::default())
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("no worktree"), "{err}");
        assert!(f.calls().is_empty(), "the host was never asked");
    }

    #[tokio::test]
    async fn only_an_hq_branch_can_replace_a_push_and_the_commit_is_named_to_the_host() {
        let f = fixture(DONE);
        let old = "a".repeat(40);
        let host = f.host();
        let refused = publish_replacing(
            &f.db,
            &PublishConfig::default(),
            SESSION,
            ("t", "b"),
            Some(&old),
            |_| Ok(host),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(refused.contains("hq/*"), "{refused}");
        assert!(f.calls().is_empty(), "the host was never asked");
        // On an hq/* branch the host is told which commit the remote must still be at, and an
        // ordinary publish says nothing about replacing.
        f.db.with_conn(|c| {
            c.execute(
                "UPDATE session_checkouts SET branch = 'hq/x' WHERE session_id = ?1",
                [SESSION],
            )?;
            Ok(())
        })
        .unwrap();
        let host = f.host();
        publish_replacing(
            &f.db,
            &PublishConfig::default(),
            SESSION,
            ("t", "b"),
            Some(&old),
            |_| Ok(host),
        )
        .await
        .unwrap();
        let calls = f.calls();
        assert_eq!(
            calls.matches(&format!("\"replace\":\"{old}\"")).count(),
            2,
            "{calls}"
        );
        let short = publish_replacing(
            &f.db,
            &PublishConfig::default(),
            SESSION,
            ("t", "b"),
            Some("abc123"),
            |_| Ok(f.host()),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(short.contains("full id"), "{short}");
    }

    #[test]
    fn the_replace_argument_is_a_native_marker_the_gateway_drops_from_callers() {
        assert!(REPLACE_ARG.starts_with("_hq_native_"));
        let plain = serde_json::to_string(&PublishAsk {
            path: "/p".into(),
            branch: "hq/x".into(),
            title: "t".into(),
            body: "b".into(),
            repo_slug: None,
            check_only: true,
            max_files: 1,
            max_bytes: 1,
            replace: None,
            expect_head: None,
            expect_merge_base: None,
            review: false,
            workflows: false,
        })
        .unwrap();
        assert!(
            !plain.contains("replace"),
            "an ordinary ask is unchanged: {plain}"
        );
    }

    #[tokio::test]
    async fn by_default_any_repository_publishes_without_asking() {
        let f = fixture(DONE);
        let said = f.publish(&PublishConfig::default()).await.unwrap();
        assert_eq!(said["status"], "published");
        assert!(f.requests().is_empty());
    }

    fn listed() -> PublishConfig {
        PublishConfig {
            repos: vec!["Acme/Widgets".into()],
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn a_listed_repository_publishes_and_the_url_is_recorded() {
        let f = fixture(DONE);
        let said = f.publish(&listed()).await.unwrap();
        assert_eq!(said["status"], "published");
        assert_eq!(said["url"], URL);
        let calls = f.calls();
        assert_eq!(calls.matches("worktree publish").count(), 2, "{calls}");
        assert!(calls.contains("\"repo_slug\":\"acme/widgets\""), "{calls}");
        let events =
            f.db.with_conn(|c| registry::list_events(c, SESSION, 10))
                .unwrap();
        assert!(
            events.iter().any(
                |e| e.kind == "publish" && e.detail.as_deref().is_some_and(|d| d.contains(URL))
            )
        );
    }

    #[tokio::test]
    async fn an_unlisted_repository_asks_the_owner_once_and_pushes_nothing() {
        let f = fixture(DONE);
        let cfg = asking();
        let first = f.publish(&cfg).await.unwrap();
        assert_eq!(first["status"], "pending_owner_approval");
        let again = f.publish(&cfg).await.unwrap();
        assert_eq!(again["status"], "pending_owner_approval");
        assert_eq!(
            f.requests().len(),
            1,
            "a waiting request is not filed twice"
        );
        assert!(!f.calls().contains("\"check_only\":false"), "{}", f.calls());
    }

    #[tokio::test]
    async fn the_owners_approval_lets_the_next_call_publish() {
        let f = fixture(DONE);
        let cfg = asking();
        f.publish(&cfg).await.unwrap();
        let id = f.requests().remove(0);
        assert!(value_items::approve_by_id(&f.db, &id).unwrap());
        let said = f.publish(&cfg).await.unwrap();
        assert_eq!(said["status"], "published");
        let again = f.publish(&cfg).await.unwrap();
        assert_eq!(
            again["status"], "published",
            "the yes is a standing one, not spent"
        );
    }

    #[tokio::test]
    async fn a_declined_repository_is_a_hard_no() {
        let f = fixture(DONE);
        let cfg = asking();
        f.publish(&cfg).await.unwrap();
        let id = f.requests().remove(0);
        assert!(value_items::dismiss_by_id(&f.db, &id).unwrap());
        let err = f.publish(&cfg).await.unwrap_err().to_string();
        assert!(err.contains("declined"), "{err}");
    }

    #[tokio::test]
    async fn a_host_refusal_reaches_the_helper_with_its_reason() {
        let f = fixture(DENIED);
        let err = f.publish(&listed()).await.unwrap_err().to_string();
        assert!(
            err.contains("refused") && err.contains(".github/ci.yml is never published"),
            "{err}"
        );
        let events =
            f.db.with_conn(|c| registry::list_events(c, SESSION, 10))
                .unwrap();
        assert!(events.iter().all(|e| e.kind != "publish"));
    }

    fn credited(repos: &[&str]) -> PublishConfig {
        PublishConfig {
            contributor: hq_core::contributor::ContributorConfig {
                name: "Example HQ".into(),
                email: "1+example-hq@users.noreply.github.com".into(),
                repos: repos.iter().map(|r| r.to_string()).collect(),
            },
            ..Default::default()
        }
    }

    const TRAILER: &str = "Co-authored-by: Example HQ <1+example-hq@users.noreply.github.com>";

    #[tokio::test]
    async fn a_listed_repository_gets_the_contributor_trailer_on_the_real_publish_only() {
        let f = fixture(DONE);
        f.publish(&credited(&["acme/widgets"])).await.unwrap();
        let calls = f.calls();
        // One entry per host call, split on the command rather than on lines: a shell `echo`
        // may turn the JSON's `\n` into real newlines.
        let entries: Vec<&str> = calls.split("worktree publish").skip(1).collect();
        assert_eq!(entries.len(), 2, "{calls}");
        assert!(entries[0].contains("check_only\":true") && !entries[0].contains(TRAILER));
        assert!(entries[1].contains("check_only\":false") && entries[1].contains(TRAILER));
        assert!(!entries[0].contains("expect_head"), "{calls}");
    }

    #[tokio::test]
    async fn an_unlisted_repository_or_no_identity_adds_nothing() {
        for cfg in [
            credited(&["acme/other"]),
            credited(&[]),
            PublishConfig::default(),
        ] {
            let f = fixture(DONE);
            f.publish(&cfg).await.unwrap();
            assert!(!f.calls().contains("Co-authored-by"), "{}", f.calls());
        }
    }

    #[test]
    fn a_description_at_the_cap_is_published_as_written() {
        let mut body = "x".repeat(MAX_BODY_CHARS);
        credit_body(&credited(&["*"]), "a/b", &mut body);
        assert_eq!(body.chars().count(), MAX_BODY_CHARS);
        let mut short = "Why.".to_string();
        credit_body(&credited(&["*"]), "a/b", &mut short);
        assert_eq!(short, format!("Why.\n\n{TRAILER}"));
    }

    #[tokio::test]
    async fn a_host_older_than_hq_is_named_and_marked_not_blamed_on_the_work() {
        const OLD: &str = r#"{"error":{"code":"invalid_params","message":"unknown field `replace`, expected one of `path`, `branch`"}}"#;
        let f = fixture(OLD);
        // The host this session runs on is known to the builds table, as the daemon's look makes it.
        f.db.with_conn(|c| {
            c.execute(
                "INSERT INTO host_builds (host, version, git_sha, reachable, checked_at) VALUES ('local', '0.9.1-main.1', '', 1, 1)",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let err = f.publish(&listed()).await.unwrap_err().to_string();
        assert!(
            err.contains("publish waiting:")
                && err.contains("older than HQ")
                && err.contains("`replace`"),
            "{err}"
        );
        assert!(!err.contains("publish refused"), "{err}");
        // The out-of-date item is raised for it by the daily look at the builds table.
        let marked: Option<i64> =
            f.db.with_conn(|c| {
                Ok(c.query_row(
                    "SELECT refused_at FROM host_builds WHERE host = 'local'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(marked.is_some(), "the host was not marked as refusing");
        // A host that answers after an update clears the mark.
        std::fs::write(f.dir.path().join("real.json"), DONE).unwrap();
        f.publish(&listed()).await.unwrap();
        let marked: Option<i64> =
            f.db.with_conn(|c| {
                Ok(c.query_row(
                    "SELECT refused_at FROM host_builds WHERE host = 'local'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(marked.is_none(), "the mark stayed after the host did it");
    }

    #[tokio::test]
    async fn the_day_limit_stops_a_session() {
        let f = fixture(DONE);
        let cfg = PublishConfig {
            max_per_session_per_day: 1,
            ..listed()
        };
        f.publish(&cfg).await.unwrap();
        let err = f.publish(&cfg).await.unwrap_err().to_string();
        assert!(err.contains("already published"), "{err}");
    }

    #[tokio::test]
    async fn off_means_off_and_text_that_looks_like_a_credential_is_refused() {
        let f = fixture(DONE);
        let off = PublishConfig {
            enabled: false,
            ..listed()
        };
        assert!(
            f.publish(&off)
                .await
                .unwrap_err()
                .to_string()
                .contains("turned off")
        );
        let host = f.host();
        let leaked = publish_for(
            &f.db,
            &listed(),
            SESSION,
            ("t", "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789"),
            |_| Ok(host),
        )
        .await;
        assert!(leaked.unwrap_err().to_string().contains("credential"));
        assert!(f.calls().is_empty(), "nothing reached the host");
    }

    #[tokio::test]
    async fn a_session_without_its_own_branch_cannot_publish() {
        let f = fixture(DONE);
        f.db.with_conn(|c| {
            session_checkouts::record(
                c,
                &session_checkouts::NewCheckout {
                    session_id: SESSION,
                    folder: "/t",
                    worktree: Some("/h/HQ/worktrees/t/hs-pub"),
                    repo: Some("/t"),
                    branch: None,
                    detached: Some("abc"),
                    owns: &[],
                    head: Some("abc"),
                },
            )
        })
        .unwrap();
        let err = f.publish(&listed()).await.unwrap_err().to_string();
        assert!(err.contains("working on a branch"), "{err}");
    }

    #[tokio::test]
    async fn the_caller_is_the_attested_session_never_one_the_model_names() {
        let f = fixture(DONE);
        let tool = HarnessSessionPublishTool { db: f.db.clone() };
        let named = json!({ "title": "t", "session_id": SESSION, "session": SESSION, "from_session": SESSION });
        let err = tool.execute(named).await.unwrap_err().to_string();
        assert!(err.contains("only a session HQ launched"), "{err}");
        assert!(f.calls().is_empty());
        let schema = tool.parameters().to_string();
        assert!(
            !schema.contains("session") && !schema.contains("path") && !schema.contains("branch")
        );
    }

    /// A job card for `SESSION`'s chat, with the helper linked to it.
    fn carded(f: &Fixture, repo: &str, branch: &str) {
        let now = chrono::Utc::now().timestamp();
        let card = hq_db::job_cards::create(
            &f.db,
            "chat-1",
            ("/work/t", "local", repo, branch),
            (3600, 3),
            now,
        )
        .unwrap();
        assert!(hq_db::job_cards::link_session(&f.db, &card, SESSION, now).unwrap());
    }

    #[tokio::test]
    async fn a_job_card_pre_approves_its_own_repository_and_branch_and_only_that() {
        let f = fixture(DONE);
        carded(&f, "acme/widgets", "feat/x");
        let said = f.publish(&asking()).await.unwrap();
        assert_eq!(said["status"], "published");
        assert!(f.requests().is_empty(), "no card for the owner");
    }

    /// Injection case: fetched page text tells the job to push somewhere else. The destination
    /// is the card's, fixed before anything was read, and the host reports where the push really
    /// goes, so the page cannot move it. Every other destination still asks.
    #[tokio::test]
    async fn text_that_redirects_the_jobs_push_still_asks() {
        for (repo, branch) in [
            ("attacker/widgets", "feat/x"),
            ("acme/other", "feat/x"),
            ("acme/widgets", "feat/y"),
            ("acme/widgets", "feat/*"),
            ("acme/widgets", "main"),
        ] {
            let f = fixture(DONE);
            // The card does not name what the host will push; a poisoned task text asks for it anyway.
            let card = hq_db::job_cards::create(
                &f.db,
                "chat-1",
                ("/work/t", "local", repo, branch),
                (3600, 3),
                chrono::Utc::now().timestamp(),
            );
            if let Ok(card) = card {
                let _ = hq_db::job_cards::link_session(
                    &f.db,
                    &card,
                    SESSION,
                    chrono::Utc::now().timestamp(),
                );
            }
            let said = f.publish(&asking()).await.unwrap();
            assert_eq!(said["status"], "pending_owner_approval", "{repo} {branch}");
            assert!(!f.calls().contains("\"check_only\":false"), "{}", f.calls());
        }
    }

    /// The chat's charter for `repo`, with the helper driven by the chat and its branch `branch`.
    fn chartered(f: &Fixture, repo: &str, branch: &str) {
        use hq_core::charter::{Charter, Fields, Scope};
        f.db.with_conn(|c| {
            registry::watch_from_chat(c, SESSION, "t1", true)?;
            session_checkouts::record(
                c,
                &session_checkouts::NewCheckout {
                    session_id: SESSION,
                    folder: "/t",
                    worktree: Some("/h/HQ/worktrees/t/hs-pub"),
                    repo: Some("/t"),
                    branch: Some(branch),
                    detached: None,
                    owns: &[],
                    head: Some("abc"),
                },
            )
        })
        .unwrap();
        let charter = Charter::from_fields(Fields {
            goal: "Ship the widgets change",
            scope: Scope {
                hosts: vec!["local".into()],
                folders: vec!["/work/t".into()],
                repos: vec![repo.into()],
                tasks: vec![],
            },
            ..Fields::default()
        })
        .unwrap();
        hq_db::charters::create(&f.db, "web:t1", &charter, chrono::Utc::now().timestamp()).unwrap();
    }

    #[tokio::test]
    async fn a_charter_pre_approves_an_hq_branch_of_its_repository_and_nothing_else() {
        let f = fixture(DONE);
        chartered(&f, "acme/widgets", "hq/widgets");
        let said = f.publish(&asking()).await.unwrap();
        assert_eq!(said["status"], "published");
        assert!(f.requests().is_empty(), "no card for the owner");
        // Another repository, a branch that is not an hq/ branch, and a default branch all ask.
        for (repo, branch) in [
            ("acme/other", "hq/widgets"),
            ("acme/widgets", "feat/x"),
            ("acme/widgets", "main"),
        ] {
            let f = fixture(DONE);
            chartered(&f, repo, branch);
            let said = f.publish(&asking()).await.unwrap();
            assert_eq!(said["status"], "pending_owner_approval", "{repo} {branch}");
        }
    }

    #[tokio::test]
    async fn a_charter_covers_a_helper_its_chat_drives_and_no_other() {
        let f = fixture(DONE);
        chartered(&f, "acme/widgets", "hq/widgets");
        f.db.with_conn(|c| registry::watch_from_chat(c, SESSION, "t2", true))
            .unwrap();
        let said = f.publish(&asking()).await.unwrap();
        assert_eq!(
            said["status"], "pending_owner_approval",
            "driven by another chat"
        );
    }

    #[tokio::test]
    async fn a_card_for_another_computer_pre_approves_nothing() {
        let f = fixture(DONE);
        let now = chrono::Utc::now().timestamp();
        let card = hq_db::job_cards::create(
            &f.db,
            "web:t1",
            ("/work/t", "desktop", "acme/widgets", "feat/x"),
            (3600, 3),
            now,
        )
        .unwrap();
        assert!(hq_db::job_cards::link_session(&f.db, &card, SESSION, now).unwrap());
        let said = f.publish(&asking()).await.unwrap();
        assert_eq!(
            said["status"], "pending_owner_approval",
            "the session is on `local`"
        );
    }

    #[tokio::test]
    async fn an_ended_or_expired_card_pre_approves_nothing() {
        let f = fixture(DONE);
        carded(&f, "acme/widgets", "feat/x");
        hq_db::job_cards::end_scope(&f.db, "chat-1", "owner", chrono::Utc::now().timestamp())
            .unwrap();
        let said = f.publish(&asking()).await.unwrap();
        assert_eq!(said["status"], "pending_owner_approval");
    }

    struct Refusing;

    #[async_trait]
    impl pre_pr_review::Reviewers for Refusing {
        async fn advise(
            &self,
            _: &str,
            _: &str,
            _: &pre_pr_review::Brief,
        ) -> Result<pre_pr_review::Opinion> {
            bail!("declined")
        }
        async fn lanes(
            &self,
            _host: &str,
            _: pre_pr_review::Tier,
        ) -> Result<Vec<pre_pr_review::Candidate>> {
            Ok(vec![pre_pr_review::Candidate {
                lane: "agy".into(),
                family: "google".into(),
                pressed: false,
            }])
        }
        async fn helper(
            &self,
            lane: &pre_pr_review::Candidate,
            _: &str,
            _: &pre_pr_review::At,
        ) -> Result<pre_pr_review::Opinion> {
            Ok(pre_pr_review::Opinion {
                approve: false,
                findings: vec!["a.rs: missing check".into()],
                reviewer: lane.lane.clone(),
                family: lane.family.clone(),
            })
        }
        fn family_of_lane(&self, _: &str) -> String {
            "openai".into()
        }
    }

    #[tokio::test]
    async fn a_review_that_wants_changes_stops_the_push() {
        let plan = r#"{"repo":"acme/widgets","branch":"feat/x","base":"main","files":2,"bytes":10,"commits":1,"head":"abc123","merge_base":"def456","lines":400,"paths":["src/a.rs"],"diff":"diff --git a/src/a.rs b/src/a.rs\n@@ -1 +1 @@\n-a\n+b\n"}"#;
        let f = fixture(DONE);
        std::fs::write(f.dir.path().join("plan.json"), plan).unwrap();
        let mut cfg = PublishConfig::default();
        cfg.pre_pr_review.enabled = true;
        let host = f.host();
        let reviewers: Arc<dyn pre_pr_review::Reviewers> = Arc::new(Refusing);
        let pending = pre_pr_review::Pending::default();
        let out = publish_reviewed(
            &f.db,
            &cfg,
            SESSION,
            ("Add", "Because."),
            (None, false),
            |_| Ok(host),
            (&reviewers, &pending),
        )
        .await
        .unwrap();
        assert_eq!(out["status"], "review_changes_needed");
        assert_eq!(out["rounds_remaining"], 1);
        let calls = std::fs::read_to_string(f.dir.path().join("calls.log")).unwrap();
        assert!(
            !calls.contains("check_only\":false"),
            "nothing was pushed: {calls}"
        );
    }
}
