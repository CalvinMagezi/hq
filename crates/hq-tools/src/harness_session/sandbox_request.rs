//! `sandbox_request`: a helper that hit a sandbox wall asks HQ for exactly what it needs.
//!
//! `hq_core::grants::classify` decides from the typed request and the owner's profile, never from
//! the helper's reason. An approved grant is written to `sandbox_grants`, and the session is
//! restarted (resumed, same conversation) so its sandbox carries the grant: a sandbox cannot be
//! widened on a live process. What needs the owner is filed in their inbox; the session
//! supervisor applies the answer ([`apply_owner_answers`]). The profile a task works under is bound by
//! the owner (`hq grants profile`), never by anything a helper can write. Plan:
//! `docs/plans/delegated-sandbox-grants.md`.

use crate::agent_host::AgentStatus;
use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::config::AgentHostConfig;
use hq_core::grants::{
    AskReason, Capability, Decision, GrantRequest, GrantsConfig, PathView, SandboxDelta,
    TaskContext, classify, denied_path, expand_resource, normalize, rule_covers,
};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::sandbox_grants::{self as store, NewGrant};
use hq_db::{Database, approval_requests, value_items};
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use value_items::RequestState;

const SOURCE: &str = "sandbox-grants";
const KEY_PREFIX: &str = "sandbox-grant:";
const REQUEST_TTL_SECS: i64 = 24 * 3600;
const GRANT_TTL_SECS: i64 = 24 * 3600;
/// Declined or refused requests after which HQ stops forwarding more from one session.
const MAX_SETBACKS: usize = 3;
const MAX_WAITING: usize = 3;
const MAX_TEXT_CHARS: usize = 300;
/// The audit note on a grant HQ's own policy approved (`agent_host.autonomy`).
const AUTO_NOTE: &str =
    "approved by HQ's helper policy: routine for this project, no secret, no unknown host";
/// How long one host call may take while applying answers, so a sleeping host cannot stall a sweep.
const SWEEP_HOST_TIMEOUT: Duration = Duration::from_secs(3);
/// How long one pass over the waiting sessions may take; the rest wait for the next sweep.
const PASS_BUDGET: Duration = Duration::from_secs(20);
const APPLIED_NOTE: &str = "HQ applied the sandbox access that was approved and restarted you. Retry the command that was blocked.";
/// Said when the owner took access back. It does not name what: the helper reads that from the denial.
const TAKEN_BACK_NOTE: &str = "The owner took back some of the sandbox access you had, and HQ restarted you without it. Do not ask for it again or try another route to it; finish what you can without it and report what is blocked.";
/// How long a restart waits for the helper to finish its turn before it stops it anyway.
const SETTLE_WAIT: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Approved { id: String },
    Pending { id: String },
    Declined,
    Refused(String),
    Stopped,
    TooMany,
}

/// What the broker knows about the asking session.
pub(super) struct Asker<'a> {
    pub session: &'a str,
    pub cwd: &'a Path,
    pub task: Option<&'a str>,
    pub host: &'a str,
    /// What HQ may answer by itself for this session; `None` answers nothing.
    pub auto: Option<&'a AutoPolicy>,
}

/// What HQ may answer by itself (`agent_host.autonomy`), with the owner's work folders.
pub(super) struct AutoPolicy {
    pub cfg: hq_core::config::AutonomyConfig,
    pub agent_host: AgentHostConfig,
}

impl AutoPolicy {
    pub(super) fn of(agent_host: &AgentHostConfig) -> Self {
        Self {
            cfg: agent_host.autonomy.clone(),
            agent_host: agent_host.clone(),
        }
    }
}

fn key_for(id: &str) -> String {
    format!("{KEY_PREFIX}{id}")
}

/// The repository a session works in: the folder a worktree was made from, else where it runs.
/// A standing rule for a repository applies to every session in it.
pub(super) fn repo_root(db: &Database, session: &str, cwd: &str) -> String {
    db.with_conn(|c| hq_db::session_checkouts::get(c, session))
        .ok()
        .flatten()
        .and_then(|k| k.repo.or(Some(k.folder)))
        .unwrap_or_else(|| cwd.to_string())
}

/// The scopes the owner's standing rules can reach this session through: its task and its
/// repository. (Its own scope holds its own grants, which are not rules.)
pub(super) fn rule_scopes(
    db: &Database,
    session: &str,
    task: Option<&str>,
    cwd: &str,
) -> Vec<String> {
    let mut out: Vec<String> = task
        .map(|t| format!("{}{t}", store::TASK_SCOPE))
        .into_iter()
        .collect();
    out.push(format!(
        "{}{}",
        store::REPO_SCOPE,
        repo_root(db, session, cwd)
    ));
    out
}

/// What a standing rule would let `req` do, when one covers it: exactly the resource asked for.
fn covered_by_rule(
    db: &Database,
    paths: &dyn PathView,
    asker: &Asker,
    req: &GrantRequest,
    now: i64,
) -> Result<Option<(SandboxDelta, String)>> {
    let scopes = rule_scopes(db, asker.session, asker.task, &asker.cwd.to_string_lossy());
    let home = paths.home();
    for rule in store::rules_for(db, &scopes, now)? {
        let Ok(cap) = serde_json::from_value::<Capability>(json!(rule.capability)) else {
            continue;
        };
        let mut resource = expand_resource(cap, &rule.resource, &home);
        if matches!(cap, Capability::FsRead | Capability::FsWrite) {
            resource = paths.canonical(&resource);
        }
        if rule_covers(cap, &resource, req) {
            return Ok(Some((delta_for_owner_approval(req), rule.id)));
        }
    }
    Ok(None)
}

/// A repository-wide "remember this login" the owner made that is still in force, as its rule id
/// and when it ends. Only a rule for exactly this folder in this session's repository counts: not a
/// task rule, not another repository's, and never an access rule (`fs_read` on the folder).
fn remembered_login(
    db: &Database,
    paths: &dyn PathView,
    asker: &Asker,
    req: &GrantRequest,
    now: i64,
) -> Result<Option<(String, i64)>> {
    let scopes: Vec<String> =
        rule_scopes(db, asker.session, asker.task, &asker.cwd.to_string_lossy())
            .into_iter()
            .filter(|s| s.starts_with(store::REPO_SCOPE))
            .collect();
    let home = paths.home();
    for rule in store::rules_for(db, &scopes, now)? {
        if rule.capability != super::sandbox_access::LOGIN_RULE {
            continue;
        }
        let resource = paths.canonical(&expand_resource(Capability::FsRead, &rule.resource, &home));
        if resource == req.resource
            && let Some(until) = rule.expires_at
        {
            return Ok(Some((rule.id, until)));
        }
    }
    Ok(None)
}

/// The profile this session works under: the owner's binding for the session or its task.
pub(super) fn profile_name(db: &Database, session: &str) -> Option<String> {
    let task = db
        .with_conn(|c| hq_db::harness_sessions_registry::get(c, session))
        .ok()
        .flatten()
        .and_then(|row| row.mission_id);
    store::profile_for(db, session, task.as_deref())
        .ok()
        .flatten()
}

/// The paths of the computer a session runs on, asked of its host: that is where the home
/// directory and the symlinks are, and it is not always the machine HQ runs on.
pub(super) struct HostPaths {
    host: crate::agent_host::Host,
    home: PathBuf,
}

impl HostPaths {
    /// None when the host cannot resolve paths (an older host), so nothing is decided blind.
    pub(super) fn probe(host: crate::agent_host::Host) -> Option<Self> {
        let home = host.realpaths(&[])?.home;
        Some(Self {
            host,
            home: PathBuf::from(home),
        })
    }
}

impl PathView for HostPaths {
    fn home(&self) -> PathBuf {
        self.home.clone()
    }
    fn canonical(&self, path: &str) -> String {
        match self.host.realpaths(&[path.to_string()]) {
            Some(found) if found.resolved.len() == 1 => {
                found.resolved.into_iter().next().unwrap_or_default()
            }
            // An answer that cannot be read leaves the path as written; `classify` then judges
            // an unresolved path, and a symlink on this host cannot be seen through.
            _ => path.to_string(),
        }
    }
}

fn shown(text: &str) -> String {
    let clipped: String = text.chars().take(MAX_TEXT_CHARS).collect();
    clipped
        .chars()
        .filter(|c| !c.is_control() || *c == ' ')
        .collect::<String>()
        .escape_debug()
        .to_string()
}

fn describe(req: &GrantRequest) -> String {
    let what = match req.capability {
        Capability::FsWrite => "write to",
        Capability::FsRead => "read",
        Capability::Loopback if req.resource == hq_core::grants::EPHEMERAL_PORTS => {
            return "connect to local services on any port except HQ's own, adb, Ollama and SSH (a build tool's daemon or a test runner's listener)".to_string();
        }
        Capability::Loopback => "connect to local port",
        Capability::Egress => "reach",
    };
    format!("{what} {}", shown(&req.resource))
}

/// Applies the owner's answers to requests this session had waiting. Approval counts only when
/// it is signed and unspent, and spends it.
pub(super) fn settle_pending(db: &Database, session: &str, now: i64) -> Result<()> {
    for grant in store::pending_for_session(db, session, now)? {
        let key = key_for(&grant.id);
        let latest = value_items::latest_engagement_by_dedup(db, &key)?;
        if RequestState::from_latest(latest, chrono::Utc::now()) == RequestState::Declined {
            store::decide(db, &grant.id, store::DECLINED, now, None)?;
            continue;
        }
        let signed = value_items::is_signed_approval(db, &key)?
            && super::folder_request::approval_unspent(db, &key)?;
        if signed && value_items::consume_approval(db, &key)? {
            store::decide(
                db,
                &grant.id,
                store::ACTIVE,
                now,
                Some(now + GRANT_TTL_SECS),
            )?;
        }
    }
    Ok(())
}

/// Approves the waiting requests of a session that a standing rule now covers, so one "allow for
/// this repository" answers every helper that asked. A request the owner already answered keeps
/// that answer: its card is retired first, and only an unanswered card can be.
fn approve_covered(db: &Database, paths: &dyn PathView, asker: &Asker, now: i64) -> Result<()> {
    for grant in store::pending_for_session(db, asker.session, now)? {
        let Ok(capability) = serde_json::from_value::<Capability>(json!(grant.capability)) else {
            continue;
        };
        let req = GrantRequest {
            capability,
            resource: grant.resource.clone(),
        };
        let Some((_, rule_id)) = covered_by_rule(db, paths, asker, &req, now)? else {
            continue;
        };
        let key = key_for(&grant.id);
        let Some(item) = value_items::find_active_by_dedup(db, ValueKind::ActionNeeded, &key)?
        else {
            continue;
        };
        if value_items::retire(db, &item.id)? {
            store::approve_by_rule(db, &grant.id, &rule_id, now, now + GRANT_TTL_SECS)?;
        }
    }
    Ok(())
}

/// Applies what the owner answered since a helper last asked, so an answer on any surface takes
/// effect without the helper calling again. The session supervisor calls this on every sweep.
pub fn apply_owner_answers(db: &Arc<Database>) -> Result<()> {
    // The timer and the host event loop both sweep; two passes at once would send a note twice.
    static APPLYING: Mutex<()> = Mutex::new(());
    let Ok(_only_pass) = APPLYING.try_lock() else {
        return Ok(());
    };
    let (now, began) = (chrono::Utc::now().timestamp(), Instant::now());
    store::expire_stale(db, now)?;
    for session in store::sessions_awaiting(db, now)? {
        if began.elapsed() >= PASS_BUDGET {
            break;
        }
        if let Err(e) = apply_for(db, &session, now) {
            tracing::warn!(session, error = %e, "applying a sandbox access answer failed");
        }
    }
    Ok(())
}

fn apply_for(db: &Arc<Database>, session: &str, now: i64) -> Result<()> {
    if is_restarting(session) {
        return Ok(());
    }
    let row = db.with_conn(|c| hq_db::harness_sessions_registry::get(c, session))?;
    // A stopped session is never brought back for this: its next launch carries what is in force.
    let Some(row) = row.filter(|r| r.status == hq_db::harness_sessions_registry::STATUS_RUNNING)
    else {
        return Ok(());
    };
    let host =
        crate::agent_host::host(Some(&row.host))?.with_command_timeout_dyn(SWEEP_HOST_TIMEOUT);
    // Recording an answer touches nothing the helper is doing, and a late one must not lapse.
    settle_pending(db, session, now)?;
    let Some(agent) = host.agent(&row.agent_name)?.filter(|a| !a.exited) else {
        return Ok(());
    };
    let cwd = PathBuf::from(&row.cwd);
    let asker = Asker {
        session,
        cwd: &cwd,
        task: row.mission_id.as_deref(),
        host: &row.host,
        auto: None,
    };
    if !store::rules_for(db, &rule_scopes(db, session, asker.task, &row.cwd), now)?.is_empty()
        && let Some(paths) = HostPaths::probe(host.clone())
    {
        approve_covered(db, &paths, &asker, now)?;
    }
    let note = match follow_up(db, session, agent.status)? {
        None => return Ok(()),
        Some(FollowUp::TellDeclined) => decline_note(db, session)?,
        Some(FollowUp::TakeBack) => {
            // Stays owed until the process is stopped, so one that cannot restart yet (it has
            // sub-helpers running) is tried again on a later sweep.
            if let Restart::Blocked(why) = restart_with_note(db, session, TAKEN_BACK_NOTE, false) {
                tracing::info!(session, why, "access the owner took back is still in use");
            }
            None
        }
        Some(FollowUp::Restart) => match plan_restart(db, session) {
            Restart::Blocked(why) => Some(format!(
                "The sandbox access you asked for was approved, but HQ could not restart you to apply it ({why}). It takes effect the next time your session is started. Tell the user that."
            )),
            Restart::Scheduled | Restart::NotDue => None,
        },
    };
    // Typed on the bounded host, and not recorded as steering: the task's status is not HQ's to move.
    if let Some(note) = note {
        host.submit(&row.agent_name, &note)?;
    }
    Ok(())
}

/// The declines the session has not heard of, as one message, marked told before it is sent: a
/// send that fails after typing must not repeat it, and asking again still reads the answer.
fn decline_note(db: &Database, session: &str) -> Result<Option<String>> {
    let declined = store::untold_declines(db, session)?;
    if declined.is_empty() {
        return Ok(None);
    }
    let mut what = Vec::new();
    for g in &declined {
        what.push(format!("{} {}", g.capability, shown(&g.resource)));
        store::mark_decline_told(db, &g.id)?;
    }
    Ok(Some(format!(
        "The owner declined your sandbox access request for: {}. Do not ask for it again or try another route to it; finish what you can without it and report what is blocked.",
        what.join(", ")
    )))
}

#[derive(Debug, PartialEq, Eq)]
enum FollowUp {
    /// The owner took back access it runs with.
    TakeBack,
    Restart,
    TellDeclined,
}

/// What an idle session is owed. A busy one is left for a later sweep: a restart or a message in
/// the middle of a turn would cut its work off.
fn follow_up(db: &Database, session: &str, status: AgentStatus) -> Result<Option<FollowUp>> {
    if !matches!(status, AgentStatus::Idle | AgentStatus::Done) {
        return Ok(None);
    }
    Ok(if store::taken_back_due(db, session)? {
        Some(FollowUp::TakeBack)
    } else if store::restart_due(db, session)? {
        Some(FollowUp::Restart)
    } else {
        (!store::untold_declines(db, session)?.is_empty()).then_some(FollowUp::TellDeclined)
    })
}

fn file_for_owner(
    db: &Database,
    id: &str,
    asker: &Asker,
    req: &GrantRequest,
    reason: &str,
    credential: bool,
) -> Result<()> {
    let why = if credential {
        "HQ could not approve it by itself: this is a saved login, which only you can reveal. \
         Approving lets this one session use it, read-only, for up to a day, and anything the \
         login can do, the helper can do while it runs. It reaches only the hosts you separately \
         allow, and no other session, task or repository is covered."
    } else {
        "HQ could not approve it by itself: it is outside the access this task was given. \
         Approving applies to this session only and lasts up to a day; the session restarts to \
         pick it up."
    };
    let title = format!("A helper wants to {}", describe(req));
    let body = format!(
        "Helper session {} asked to {}. {why} The helper's own words, not HQ's: \"{}\". \
         Dismiss to refuse.",
        shown(asker.session),
        describe(req),
        shown(reason),
    );
    let mut item =
        ValueItem::new(SOURCE, ValueKind::ActionNeeded, title, body).with_dedup_key(key_for(id));
    item.expires_at = Some(chrono::Utc::now() + chrono::Duration::seconds(REQUEST_TTL_SECS));
    approval_requests::file(db, &item)?;
    Ok(())
}

/// The change one owner-approved request applies: exactly the resource asked for, nothing wider.
fn delta_for_owner_approval(req: &GrantRequest) -> SandboxDelta {
    let mut d = SandboxDelta::default();
    match req.capability {
        Capability::FsWrite => d.writable.push(PathBuf::from(&req.resource)),
        Capability::FsRead => d.readable.push(PathBuf::from(&req.resource)),
        Capability::Loopback if req.resource == hq_core::grants::EPHEMERAL_PORTS => {
            d.loopback_ephemeral = true;
        }
        Capability::Loopback => d.loopback_ports.extend(req.resource.parse::<u16>()),
        Capability::Egress => {
            // `normalize` made the resource `host:port`; anything else never reaches here.
            if let Some((host, port)) = req.resource.rsplit_once(':')
                && let Ok(port) = port.parse()
            {
                d.allow.push((host.to_string(), port));
            }
        }
    }
    d
}

fn existing(
    db: &Database,
    session: &str,
    capability: &str,
    resource: &str,
    now: i64,
) -> Result<Option<Outcome>> {
    Ok(
        store::open_for(db, session, capability, resource, now)?.map(|open| {
            match open.state.as_str() {
                store::ACTIVE => Outcome::Approved { id: open.id },
                _ => Outcome::Pending { id: open.id },
            }
        }),
    )
}

/// Decides one request and records it. Everything but the restart happens here.
pub(super) fn decide(
    db: &Database,
    cfg: &GrantsConfig,
    paths: &dyn PathView,
    asker: &Asker,
    req: &GrantRequest,
    reason: &str,
    now: i64,
) -> Result<Outcome> {
    if hq_db::tasks::has_hidden_chars(&req.resource) || req.resource.contains('\0') {
        return Ok(Outcome::Refused(
            "the request has control or invisible characters, so it cannot be shown to the owner"
                .into(),
        ));
    }
    if super::envelope::is_paused(db, asker.session) {
        return Ok(Outcome::Refused(super::envelope::PAUSED_TEXT.into()));
    }
    store::expire_stale(db, now)?;
    settle_pending(db, asker.session, now)?;
    let mut req = normalize(req);
    if matches!(req.capability, Capability::FsRead | Capability::FsWrite) {
        // `~/.azure` means the home of the computer the session runs on, which a helper that
        // never printed its home cannot spell out.
        req.resource = expand_resource(req.capability, &req.resource, &paths.home());
        req.resource = paths.canonical(&req.resource);
    }
    let capability = serde_json::to_value(req.capability)?
        .as_str()
        .unwrap_or_default()
        .to_string();
    if let Some(found) = existing(db, asker.session, &capability, &req.resource, now)? {
        return Ok(found);
    }
    if store::declined_for(db, asker.session, &capability, &req.resource)? {
        return Ok(Outcome::Declined);
    }
    if store::setbacks(db, asker.session)? >= MAX_SETBACKS {
        return Ok(Outcome::Stopped);
    }
    if store::pending_for_session(db, asker.session, now)?.len() >= MAX_WAITING {
        return Ok(Outcome::TooMany);
    }
    // Compare like with like: a home reached through a link, or a profile path that is one, must
    // match the canonical resource.
    let home = PathBuf::from(paths.canonical(&paths.home().to_string_lossy()));
    let home = home.as_path();
    let profile = profile_name(db, asker.session)
        .and_then(|name| cfg.profiles.get(&name))
        .map(|p| {
            let mut r = p.resolved(home);
            for list in [&mut r.writable, &mut r.readable] {
                *list = list.iter().map(|x| paths.canonical(x)).collect();
            }
            r
        });
    let worktree = asker
        .cwd
        .canonicalize()
        .unwrap_or_else(|_| asker.cwd.to_path_buf());
    let ctx = TaskContext {
        home: home.to_path_buf(),
        worktree,
        profile,
    };
    let reason: String = reason.chars().take(MAX_TEXT_CHARS).collect();
    let until = Some(now + REQUEST_TTL_SECS);
    let mut decision = classify(&req, &ctx);
    // A helper under a job card is logged against it, and one that asks for something no job has a
    // reason to ask for is paused (docs/security/JOB_ENVELOPES.md).
    if let Some(why) = super::envelope::observe_grant(db, asker.session, &req, &decision, now) {
        return Ok(Outcome::Refused(format!(
            "HQ paused you: {why} Tell the owner what you were doing; they can resume you."
        )));
    }
    let mut approved_note = String::new();
    // A request outside the profile that the owner's standing access covers is approved without
    // asking; a refusal is never overridden.
    // A saved login is never covered by a rule: each session asks the owner.
    let credential = matches!(decision, Decision::Ask(AskReason::Credentials));
    if matches!(decision, Decision::Ask(_))
        && !credential
        && let Some((d, rule_id)) = covered_by_rule(db, paths, asker, &req, now)?
    {
        decision = Decision::Approve(d);
        // The rule that approved it, so revoking the rule revokes this grant too.
        approved_note = store::rule_note(&rule_id);
    }
    // The chat's charter names the folder (`docs/security/CHARTERS.md`, class "grants"): a path
    // inside it is the owner's yes already. A login, a refusal, a port and a host never get here.
    if matches!(decision, Decision::Ask(_))
        && !credential
        && approved_note.is_empty()
        && super::charter_grants::covers(db, asker.session, &req, now)
    {
        decision = Decision::Approve(delta_for_owner_approval(&req));
        approved_note = super::charter_grants::NOTE.to_string();
    }
    // What is routine for the helper's own project (a registry, a build cache, a scratch folder,
    // a test port) is answered by HQ's fixed policy, not by a card. Never a saved login, and a
    // refusal stands. The grant is logged like any other, as decided by policy.
    if let (Decision::Ask(_), false, Some(auto)) = (&decision, credential, asker.auto)
        && auto.cfg.auto_grants_on()
    {
        let repo = paths.canonical(&repo_root(db, asker.session, &asker.cwd.to_string_lossy()));
        let actx = hq_core::grants::auto::AutoContext {
            home,
            worktree: &ctx.worktree,
            repo: Path::new(&repo),
            in_work_root: super::autonomy::in_work_root(&auto.agent_host, &repo),
            cfg: &auto.cfg,
        };
        if let Decision::Approve(d) = hq_core::grants::auto::apply(decision.clone(), &req, &actx) {
            decision = Decision::Approve(d);
            approved_note = AUTO_NOTE.to_string();
        }
    }
    // A login the owner chose to remember for this repository (for a work day) is revealed to this
    // session without a card. It is still one exact folder, read-only, for this session only.
    let mut expires_at = Some(now + GRANT_TTL_SECS);
    if credential && let Some((rule_id, until)) = remembered_login(db, paths, asker, &req, now)? {
        decision = Decision::Approve(SandboxDelta {
            reveal: vec![PathBuf::from(&req.resource)],
            ..Default::default()
        });
        approved_note = store::rule_note(&rule_id);
        expires_at = Some(until.min(now + GRANT_TTL_SECS));
    }
    // While the owner's Skip permissions covers this helper nothing it may be given waits for them.
    // What is refused outright (HQ's own keys and database) stays refused.
    if matches!(decision, Decision::Ask(_)) && super::skip_cover::covers(db, asker.session, now) {
        decision = Decision::Approve(match credential {
            true => SandboxDelta {
                reveal: vec![PathBuf::from(&req.resource)],
                ..Default::default()
            },
            false => delta_for_owner_approval(&req),
        });
        approved_note = super::skip_cover::NOTE.to_string();
    }
    let credential = credential && !matches!(decision, Decision::Approve(_));
    let (state, by, note, delta, expires) = match decision {
        Decision::Approve(d) => (
            store::ACTIVE,
            store::BY_POLICY,
            approved_note,
            d,
            expires_at,
        ),
        Decision::Ask(why) => (
            store::PENDING,
            store::BY_SYSTEM,
            why.text().into(),
            match credential {
                true => SandboxDelta {
                    reveal: vec![PathBuf::from(&req.resource)],
                    ..Default::default()
                },
                false => delta_for_owner_approval(&req),
            },
            until,
        ),
        Decision::Refuse(why) => (
            store::REFUSED,
            store::BY_SYSTEM,
            why.text().into(),
            SandboxDelta::default(),
            None,
        ),
    };
    let filed = store::file(
        db,
        &NewGrant {
            session_id: asker.session,
            task_id: asker.task,
            host: asker.host,
            repo: &repo_root(db, asker.session, &asker.cwd.to_string_lossy()),
            capability: &capability,
            resource: &req.resource,
            delta: &delta,
            state,
            decided_by: by,
            helper_reason: &reason,
            decision_note: &note,
            expires_at: expires,
        },
        now,
    );
    let id = match filed {
        Ok(id) => id,
        // A parallel call filed the same request first: answer from that one.
        Err(e) => match existing(db, asker.session, &capability, &req.resource, now)? {
            Some(found) => return Ok(found),
            None => return Err(e),
        },
    };
    Ok(match state {
        store::ACTIVE => Outcome::Approved { id },
        store::PENDING => {
            file_for_owner(db, &id, asker, &req, &reason, credential)?;
            Outcome::Pending { id }
        }
        _ => Outcome::Refused(note),
    })
}

/// What a launch of `session` carries: its active grants and the access profile the owner bound
/// to it. Every path is checked again here, resolved, because the stored rows and the profile
/// are not trusted to still be what `classify` once approved.
#[cfg(test)]
pub(super) fn launch_delta(
    db: &Database,
    cfg: &AgentHostConfig,
    session: &str,
    paths: Option<&dyn PathView>,
    now: i64,
) -> SandboxDelta {
    launch_delta_with(db, cfg, session, paths, now, SandboxDelta::default())
}

/// [`launch_delta`] plus `presets`: the toolchain registries and caches the project's own files
/// call for (`autonomy::preset_grants`). They pass the same checks as everything else here.
pub(super) fn launch_delta_with(
    db: &Database,
    cfg: &AgentHostConfig,
    session: &str,
    paths: Option<&dyn PathView>,
    now: i64,
    presets: SandboxDelta,
) -> SandboxDelta {
    // A new process never carries what was taken back.
    if let Err(e) = store::clear_taken_back(db, session) {
        tracing::warn!(session, error = %e, "sandbox grants: taken back access not settled at launch");
    }
    let Some(paths) = paths else {
        return SandboxDelta::default();
    };
    // This launch carries what is in force, so no further restart is owed for it. Cleared before
    // the read, so a grant that lands afterwards stays due.
    if let Err(e) = store::clear_restart_due(db, session) {
        tracing::warn!(session, error = %e, "sandbox grants: restart flag not cleared at launch");
    }
    let home = PathBuf::from(paths.canonical(&paths.home().to_string_lossy()));
    let mut delta = store::delta_for_session(db, session, now).unwrap_or_default();
    // A grant names the real path it was asked for. One that leads elsewhere now was swapped for a
    // link since, by the helper or something it ran, and nobody said yes to where it leads.
    let unmoved = |p: &PathBuf| paths.canonical(&p.to_string_lossy()) == p.to_string_lossy();
    delta.writable.retain(unmoved);
    delta.readable.retain(unmoved);
    // The owner's standing access for this task and repository, read against this computer's home.
    let row = db
        .with_conn(|c| hq_db::harness_sessions_registry::get(c, session))
        .ok()
        .flatten();
    if let Some(row) = row {
        let scopes = rule_scopes(db, session, row.mission_id.as_deref(), &row.cwd);
        for rule in store::rules_for(db, &scopes, now).unwrap_or_default() {
            let Ok(cap) = serde_json::from_value::<Capability>(json!(rule.capability)) else {
                continue;
            };
            let resource = expand_resource(cap, &rule.resource, &paths.home());
            let extra = delta_for_owner_approval(&normalize(&GrantRequest {
                capability: cap,
                resource,
            }));
            delta.writable.extend(extra.writable);
            delta.readable.extend(extra.readable);
            delta.loopback_ports.extend(extra.loopback_ports);
            delta.loopback_ephemeral |= extra.loopback_ephemeral;
            delta.allow.extend(extra.allow);
        }
    }
    if let Some(name) = profile_name(db, session)
        && let Some(p) = cfg.grants.profiles.get(&name)
    {
        let base = p.delta(&paths.home());
        delta.writable.extend(base.writable);
        delta.readable.extend(base.readable);
        delta.loopback_ports.extend(base.loopback_ports);
        delta.loopback_ephemeral |= base.loopback_ephemeral;
        delta.allow.extend(base.allow);
    }
    super::autonomy::merge_delta(&mut delta, presets);
    let safe = |list: Vec<PathBuf>| -> Vec<PathBuf> {
        list.into_iter()
            .map(|p| PathBuf::from(paths.canonical(&p.to_string_lossy())))
            .filter(|p| denied_path(p, &home).is_none())
            .collect()
    };
    delta.writable = safe(delta.writable);
    delta.readable = safe(delta.readable);
    // Only this session's own owner-approved grants reach `reveal` (rules and profiles never set
    // it), and only an exact login folder survives this check.
    delta.reveal = delta
        .reveal
        .into_iter()
        .map(|p| PathBuf::from(paths.canonical(&p.to_string_lossy())))
        .filter(|p| hq_core::grants::askable_credential_dir(p, &home))
        .collect();
    delta.loopback_ports.retain(|p| *p != 0);
    delta
}

fn reply(outcome: Outcome, req: &GrantRequest, restart: &Restart) -> Value {
    let what = describe(req);
    match outcome {
        Outcome::Approved { id } => json!({
            "status": "approved",
            "grant": id,
            "restart": matches!(restart, Restart::Scheduled),
            "next": match restart {
                Restart::Scheduled => "HQ applied this to your session. Your session restarts when this turn ends and continues the same conversation. Do not retry now; you will be told when it is back.".to_string(),
                Restart::Blocked(why) => format!("HQ approved this, but could not restart you to apply it ({why}). It takes effect the next time your session is started. Tell the user that; do not retry now."),
                Restart::NotDue => "This is already in force. If the command still fails, it is not blocked by this; read the error again.".to_string(),
            },
        }),
        Outcome::Pending { id } => json!({
            "status": "pending_owner_approval",
            "grant": id,
            "next": format!("HQ could not approve '{what}' by itself and asked the owner. Tell the user you are waiting on it, carry on with anything that does not need it, then end your turn: once the owner answers and you are idle, HQ restarts you with the access or tells you it was declined. Do not keep polling; if you get another turn and have heard nothing, call sandbox_request again with the same arguments to read the answer. Do not work around the denial."),
        }),
        Outcome::Declined => json!({
            "status": "declined",
            "next": "The owner declined. Do not ask for this again or try another route to it; finish what you can without it and report what is blocked.",
        }),
        Outcome::Refused(why) => json!({
            "status": "refused",
            "reason": why,
            "next": "HQ does not grant this, and the owner was not asked. Use another approach, or report to the user that the task needs something HQ cannot give.",
        }),
        Outcome::Stopped => json!({
            "status": "stopped_asking",
            "next": "Several of your requests were declined or refused, so HQ is not forwarding more. Finish what you can and report what is blocked.",
        }),
        Outcome::TooMany => json!({
            "status": "too_many_waiting",
            "next": "Requests from this session are already waiting for the owner. Wait for their answers before asking for more.",
        }),
    }
}

/// Where the restart a grant needs stands.
pub(super) enum Restart {
    NotDue,
    Scheduled,
    Blocked(String),
}

static RESTARTING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

fn is_restarting(session: &str) -> bool {
    RESTARTING.lock().is_ok_and(|r| r.contains(session))
}

/// Restarts `session` once its turn ends, so its sandbox carries the new grant, unless it cannot
/// be restarted without losing something. Best effort after that: a failure is logged and the
/// grant stays recorded for the next launch.
pub(super) fn plan_restart(db: &Arc<Database>, session: &str) -> Restart {
    match store::restart_due(db, session) {
        Ok(true) => {}
        _ => return Restart::NotDue,
    }
    restart_with_note(db, session, APPLIED_NOTE, true)
}

/// Restarts `session` once its turn ends and tells it `note` on the way back, for a change a live
/// process cannot take (a command the owner approved, `command_request`). `grant_due` clears the
/// sandbox-grant flag; other callers have none.
pub(super) fn restart_with_note(
    db: &Arc<Database>,
    session: &str,
    note: &str,
    grant_due: bool,
) -> Restart {
    match super::control::restart_blocker(db, session) {
        Ok(None) => {}
        Ok(Some(why)) => {
            if grant_due {
                let _ = store::clear_restart_due(db, session);
            }
            return Restart::Blocked(why);
        }
        Err(e) => {
            if grant_due {
                let _ = store::clear_restart_due(db, session);
            }
            return Restart::Blocked(e.to_string());
        }
    }
    if !RESTARTING
        .lock()
        .is_ok_and(|mut r| r.insert(session.to_string()))
    {
        return Restart::Scheduled;
    }
    if grant_due {
        let _ = store::clear_restart_due(db, session);
    }
    let (db, session, note) = (db.clone(), session.to_string(), note.to_string());
    tokio::spawn(async move {
        restart(&db, &session, &note).await;
        if let Ok(mut r) = RESTARTING.lock() {
            r.remove(&session);
        }
    });
    Restart::Scheduled
}

async fn restart(db: &Arc<Database>, session: &str, note: &str) {
    let (d, id) = (db.clone(), session.to_string());
    let settled =
        tokio::task::spawn_blocking(move || super::control::wait(&d, &id, &[], SETTLE_WAIT)).await;
    if !matches!(settled, Ok(Ok(_))) {
        tracing::warn!(session, "sandbox grant restart: session never settled");
    }
    let (d, id) = (db.clone(), session.to_string());
    if let Ok(Err(e)) = tokio::task::spawn_blocking(move || super::control::stop(&d, &id)).await {
        tracing::warn!(session, error = %e, "sandbox grant restart: stop failed");
        // The next sweep tries again.
        if let Err(e) = store::set_restart_due(db, session) {
            tracing::warn!(session, error = %e, "sandbox grant restart: not marked for a retry");
        }
        return;
    }
    if let Err(e) = store::clear_taken_back(db, session) {
        tracing::warn!(session, error = %e, "sandbox grant restart: taken back access not settled");
    }
    // A restart that brings the helper back without HQ's tools leaves it unable to report or to
    // ask again, so it is tried once more (a link that blinked comes back) and, if the gap
    // stays, said plainly to the helper's lead and the owner instead of reported as applied.
    for attempt in 0..GAP_ATTEMPTS {
        let report = match super::control::resume(db, session, Some(note)).await {
            Ok(report) => report,
            Err(e) => {
                tracing::warn!(session, error = %e, "sandbox grant restart: resume failed");
                return;
            }
        };
        let Some(gap) = tools_gap(&report) else {
            return;
        };
        tracing::warn!(
            session,
            attempt,
            gap,
            "sandbox grant restart: came back without HQ's tools"
        );
        if attempt + 1 == GAP_ATTEMPTS {
            report_gap(db, session, gap);
            return;
        }
        tokio::time::sleep(GAP_RETRY_WAIT).await;
        let (d, id) = (db.clone(), session.to_string());
        if let Ok(Err(e)) = tokio::task::spawn_blocking(move || super::control::stop(&d, &id)).await
        {
            tracing::warn!(session, error = %e, "sandbox grant restart: stop before retry failed");
            return;
        }
    }
}

/// How many times a restart is tried when the helper comes back without HQ's tools.
const GAP_ATTEMPTS: usize = 2;
const GAP_RETRY_WAIT: Duration = Duration::from_secs(5);

/// Why a resumed helper has no HQ tools, from the launch report: `None` when it has them.
fn tools_gap(report: &Value) -> Option<&str> {
    if report["hq_tools_connected"] != json!(false) {
        return None;
    }
    Some(
        report["hq_tools_gap"]
            .as_str()
            .unwrap_or("its connection to HQ was not made"),
    )
}

/// Tells whoever answers for the helper that a restarted helper has no HQ tools and why (its
/// lead, the chat that watches it, or the owner's inbox), so the next step is HQ's or the owner's
/// and not a helper that silently cannot report.
fn report_gap(db: &Arc<Database>, session: &str, gap: &str) {
    let Ok(Some(row)) = db.with_conn(|c| hq_db::harness_sessions_registry::get(c, session)) else {
        return;
    };
    let note = format!(
        "It was restarted to apply sandbox access and came back without HQ's tools: {gap}. It can run, but it cannot call report_done or ask for access. Fix the cause, then restart it; until then its last message is its report."
    );
    super::report_blocked::tell_whoever_answers(db, &row, &note);
}

pub struct SandboxRequestTool {
    pub(super) db: Arc<Database>,
}

#[async_trait]
impl HqTool for SandboxRequestTool {
    fn name(&self) -> &str {
        "sandbox_request"
    }

    fn description(&self) -> &str {
        "Ask HQ for access your sandbox denies, instead of working around it. Name exactly one resource: capability fs_write or fs_read with an absolute path (or ~/path), loopback with a local port, or egress with host or host:port. HQ approves what the owner's access profile for this task covers and restarts your session (same conversation) so it applies; anything else goes to the owner, and HQ restarts or tells you once they answer and you are idle; calling again with the same arguments also reads the answer. A saved login is the one exception to \"credentials are never granted\": fs_read of exactly ~/.azure, ~/.kube, ~/.aws, ~/.config/gcloud or ~/.config/gh always asks the owner, and applies read-only to this session alone; reaching the service also needs its hosts as egress requests. ssh and signing keys, HQ's own files and other agents' state are never granted. 'reason' is shown to the owner as your words and never decides anything."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "capability": { "type": "string", "enum": ["fs_write", "fs_read", "loopback", "egress"] },
                "resource": { "type": "string", "description": "Absolute path, port number, or host[:port]" },
                "reason": { "type": "string", "description": "What you are doing and what was denied" }
            },
            "required": ["capability", "resource"]
        })
    }

    fn category(&self) -> &str {
        "harness"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let Some(session) = super::caller_session(&args).map(str::to_string) else {
            bail!(
                "only a session HQ launched can ask for sandbox access; this call did not come from one"
            );
        };
        let capability: Capability = serde_json::from_value(json!(arg_str(&args, "capability")))
            .map_err(|_| {
                anyhow::anyhow!("capability must be fs_write, fs_read, loopback or egress")
            })?;
        let req = GrantRequest {
            capability,
            resource: arg_str(&args, "resource"),
        };
        let reason = arg_str(&args, "reason");
        let db = self.db.clone();
        let (outcome, restart) = {
            let (db, session, req) = (db.clone(), session.clone(), req.clone());
            tokio::task::spawn_blocking(move || -> Result<(Outcome, Restart)> {
                let row = super::control::get_row(&db, &session)?;
                let cwd = PathBuf::from(&row.cwd);
                let auto = AutoPolicy::of(&super::agent_host_config());
                let asker = Asker {
                    session: &session,
                    cwd: &cwd,
                    task: row.mission_id.as_deref(),
                    host: &row.host,
                    auto: Some(&auto),
                };
                let cfg = super::agent_host_config().grants;
                let now = chrono::Utc::now().timestamp();
                let host = crate::agent_host::host(Some(&row.host))?;
                let Some(paths) = HostPaths::probe(host) else {
                    return Ok((
                        Outcome::Refused(
                            "the computer this session runs on cannot resolve paths for HQ yet (its host is older than this HQ); tell the user to update the host".into(),
                        ),
                        Restart::NotDue,
                    ));
                };
                let out = decide(&db, &cfg, &paths, &asker, &req, &reason, now)?;
                // A grant that took effect, on this call or since the last one, is carried by a
                // restart whatever this call's answer was.
                Ok((out, plan_restart(&db, &session)))
            })
            .await??
        };
        Ok(reply(outcome, &req, &restart))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::grants::{GrantProfile, canonical_lenient};

    struct TestPaths(PathBuf);

    impl PathView for TestPaths {
        fn home(&self) -> PathBuf {
            self.0.clone()
        }
        fn canonical(&self, path: &str) -> String {
            canonical_lenient(path)
        }
    }

    const SESSION: &str = "hs-1";

    struct Fixture {
        db: Database,
        cfg: GrantsConfig,
        auto: Option<AutoPolicy>,
        cwd: PathBuf,
        home: PathBuf,
        _dir: tempfile::TempDir,
    }

    impl Fixture {
        fn at(&self, rel: &str) -> String {
            self.home.join(rel).to_string_lossy().into_owned()
        }
    }

    fn fixture(with_profile: bool) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let db = Database::open_memory().unwrap();
        let mut cfg = GrantsConfig::default();
        cfg.profiles.insert(
            "mobile".into(),
            GrantProfile {
                writable: vec!["~/.gradle".into()],
                loopback_ports: vec![5037],
                ..Default::default()
            },
        );
        if with_profile {
            store::bind_profile(&db, SESSION, "mobile", 1).unwrap();
        }
        Fixture {
            db,
            cfg,
            auto: None,
            cwd: home.join("wt/app"),
            home,
            _dir: dir,
        }
    }

    fn ask(f: &Fixture, capability: Capability, resource: &str) -> Outcome {
        let asker = Asker {
            session: SESSION,
            cwd: &f.cwd,
            task: Some("t1"),
            host: "local",
            auto: f.auto.as_ref(),
        };
        let req = GrantRequest {
            capability,
            resource: resource.into(),
        };
        decide(
            &f.db,
            &f.cfg,
            &TestPaths(f.home.clone()),
            &asker,
            &req,
            "build failed",
            100,
        )
        .unwrap()
    }

    #[test]
    fn a_profile_covered_request_is_approved_and_reaches_the_next_launch() {
        let f = fixture(true);
        let out = ask(&f, Capability::FsWrite, &f.at(".gradle/caches"));
        assert!(matches!(out, Outcome::Approved { .. }), "{out:?}");
        let d = store::delta_for_session(&f.db, SESSION, 200).unwrap();
        assert_eq!(d.writable, vec![PathBuf::from(&f.at(".gradle/caches"))]);
        let again = ask(&f, Capability::FsWrite, &f.at(".gradle/caches"));
        assert!(
            matches!(again, Outcome::Approved { .. }),
            "asking twice files once"
        );
        assert_eq!(
            store::for_session(&f.db, SESSION, 10).unwrap().len(),
            2,
            "binding plus one grant"
        );
    }

    #[test]
    fn a_request_outside_the_profile_waits_for_the_owner_and_grants_nothing_yet() {
        let f = fixture(true);
        let out = ask(&f, Capability::Egress, "example.org");
        assert!(matches!(out, Outcome::Pending { .. }), "{out:?}");
        assert!(
            store::delta_for_session(&f.db, SESSION, 200)
                .unwrap()
                .is_empty()
        );
        let again = ask(&f, Capability::Egress, "example.org");
        assert!(matches!(again, Outcome::Pending { .. }));
        assert_eq!(
            store::pending_for_session(&f.db, SESSION, 100)
                .unwrap()
                .len(),
            1
        );
        let items = value_items::count_waiting_with_prefix(&f.db, KEY_PREFIX).unwrap();
        assert_eq!(items, 1, "one inbox item");
    }

    #[test]
    fn no_profile_means_ask_and_credentials_are_refused_without_asking_anyone() {
        let f = fixture(false);
        assert!(matches!(
            ask(&f, Capability::FsWrite, &f.at(".gradle")),
            Outcome::Pending { .. }
        ));
        let out = ask(&f, Capability::FsRead, &f.at(".ssh/id_ed25519"));
        assert!(matches!(out, Outcome::Refused(_)), "{out:?}");
        assert_eq!(
            value_items::count_waiting_with_prefix(&f.db, KEY_PREFIX).unwrap(),
            1
        );
    }

    fn credential_card_count(f: &Fixture) -> i64 {
        value_items::count_waiting_with_prefix(&f.db, KEY_PREFIX).unwrap()
    }

    #[test]
    fn a_login_folder_waits_for_the_owner_even_under_a_profile_and_reveals_nothing_yet() {
        let f = fixture(true);
        let out = ask(&f, Capability::FsRead, &f.at(".azure"));
        assert!(matches!(out, Outcome::Pending { .. }), "{out:?}");
        assert_eq!(credential_card_count(&f), 1);
        assert!(
            store::delta_for_session(&f.db, SESSION, 200)
                .unwrap()
                .is_empty(),
            "nothing is revealed until the owner answers"
        );
        let pending = store::pending_for_session(&f.db, SESSION, 100).unwrap();
        let text: String =
            f.db.with_conn(|c| {
                Ok(c.query_row(
                    "SELECT delta_json FROM sandbox_grants WHERE id = ?1",
                    [&pending[0].id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        let d: SandboxDelta = serde_json::from_str(&text).unwrap();
        assert_eq!(d.reveal, vec![PathBuf::from(f.at(".azure"))]);
        assert!(
            d.readable.is_empty(),
            "revealed, not added to the read list"
        );
        let item: String =
            f.db.with_conn(|c| {
                Ok(c.query_row(
                    "SELECT title || ' ' || body FROM value_items WHERE source_task = 'sandbox-grants'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(item.contains("saved login"), "{item}");
        assert!(item.starts_with("A helper wants to read "), "{item}");
    }

    #[test]
    fn a_tilde_path_means_the_session_computers_home() {
        let f = fixture(false);
        let out = ask(&f, Capability::FsRead, "~/.azure");
        assert!(matches!(out, Outcome::Pending { .. }), "{out:?}");
        assert!(matches!(
            ask(&f, Capability::FsRead, "~/.ssh"),
            Outcome::Refused(_)
        ));
        assert!(matches!(
            ask(&f, Capability::FsRead, "~"),
            Outcome::Refused(_)
        ));
    }

    #[test]
    fn a_standing_rule_never_answers_for_a_login_folder() {
        let f = fixture(true);
        for scope in [
            "task:t1",
            &format!(
                "repo:{}",
                repo_root(&f.db, SESSION, &f.cwd.to_string_lossy())
            ),
        ] {
            store::add_rule(&f.db, scope, "fs_read", &f.at(".azure"), "rule", 1, None).unwrap();
            store::add_rule(
                &f.db,
                scope,
                "fs_write",
                &f.home.to_string_lossy(),
                "rule",
                1,
                None,
            )
            .unwrap();
        }
        let out = ask(&f, Capability::FsRead, &f.at(".azure"));
        assert!(matches!(out, Outcome::Pending { .. }), "{out:?}");
    }

    fn repo_scope(f: &Fixture) -> String {
        format!(
            "repo:{}",
            repo_root(&f.db, SESSION, &f.cwd.to_string_lossy())
        )
    }

    #[test]
    fn a_login_the_owner_remembered_for_the_repository_is_revealed_without_a_card_until_it_lapses()
    {
        let f = fixture(true);
        let until = 100 + super::super::sandbox_access::LOGIN_TTL_SECS;
        store::add_rule(
            &f.db,
            &repo_scope(&f),
            super::super::sandbox_access::LOGIN_RULE,
            &f.at(".azure"),
            "login remembered for this repository",
            50,
            Some(until),
        )
        .unwrap();
        let out = ask(&f, Capability::FsRead, &f.at(".azure"));
        let Outcome::Approved { id } = out else {
            panic!("approved without asking: {out:?}");
        };
        assert_eq!(credential_card_count(&f), 0, "no card");
        let g = store::get(&f.db, &id).unwrap().unwrap();
        assert_eq!(g.decided_by, store::BY_POLICY);
        assert!(g.expires_at.unwrap() <= until, "never outlives the rule");
        // It still reaches only this session, only as a reveal of that one folder.
        let cfg = AgentHostConfig::default();
        let paths = TestPaths(f.home.clone());
        let mine = launch_delta(&f.db, &cfg, SESSION, Some(&paths), 200);
        assert_eq!(mine.reveal, vec![PathBuf::from(f.at(".azure"))]);
        assert!(mine.readable.is_empty() && mine.writable.is_empty());
        assert!(
            launch_delta(&f.db, &cfg, "hs-2", Some(&paths), 200)
                .reveal
                .is_empty()
        );
        // Revoking the rule revokes what it approved.
        let rule = store::all_rules(&f.db, 200).unwrap().remove(0);
        assert!(store::revoke(&f.db, &rule.id, 300).unwrap());
        assert!(
            launch_delta(&f.db, &cfg, SESSION, Some(&paths), 301)
                .reveal
                .is_empty()
        );
    }

    #[test]
    fn a_remembered_login_covers_that_folder_only_in_that_repository_and_not_after_it_lapses() {
        let f = fixture(true);
        let rule = super::super::sandbox_access::LOGIN_RULE;
        // A task rule, another repository's rule and a rule for another folder do not count.
        store::add_rule(
            &f.db,
            "task:t1",
            rule,
            &f.at(".azure"),
            "x",
            50,
            Some(90_000),
        )
        .unwrap();
        store::add_rule(
            &f.db,
            "repo:/elsewhere",
            rule,
            &f.at(".azure"),
            "x",
            50,
            Some(90_000),
        )
        .unwrap();
        store::add_rule(
            &f.db,
            &repo_scope(&f),
            rule,
            &f.at(".kube"),
            "x",
            50,
            Some(90_000),
        )
        .unwrap();
        let out = ask(&f, Capability::FsRead, &f.at(".azure"));
        assert!(matches!(out, Outcome::Pending { .. }), "{out:?}");
        assert_eq!(credential_card_count(&f), 1);
        // A rule for this repository and folder that has run out does not count either.
        let g = fixture(true);
        store::add_rule(
            &g.db,
            &repo_scope(&g),
            rule,
            &g.at(".azure"),
            "x",
            10,
            Some(99),
        )
        .unwrap();
        let out = ask(&g, Capability::FsRead, &g.at(".azure"));
        assert!(matches!(out, Outcome::Pending { .. }), "{out:?}");
    }

    #[test]
    fn an_approved_login_folder_reaches_this_session_only_and_only_as_a_reveal() {
        let f = fixture(true);
        let Outcome::Pending { id } = ask(&f, Capability::FsRead, &f.at(".azure")) else {
            panic!("pending")
        };
        assert!(store::decide(&f.db, &id, store::ACTIVE, 150, Some(500)).unwrap());
        let cfg = AgentHostConfig::default();
        let paths = TestPaths(f.home.clone());
        let mine = launch_delta(&f.db, &cfg, SESSION, Some(&paths), 200);
        assert_eq!(mine.reveal, vec![PathBuf::from(f.at(".azure"))]);
        assert!(mine.readable.is_empty() && mine.writable.is_empty());
        assert!(
            launch_delta(&f.db, &cfg, "hs-2", Some(&paths), 200)
                .reveal
                .is_empty()
        );
        assert!(
            launch_delta(&f.db, &cfg, SESSION, Some(&paths), 600)
                .reveal
                .is_empty(),
            "it expires"
        );
    }

    #[test]
    fn a_stored_reveal_that_is_not_a_login_folder_is_dropped_at_launch() {
        let f = fixture(true);
        let d = SandboxDelta {
            reveal: vec![
                PathBuf::from(f.at(".ssh")),
                PathBuf::from(f.at(".hq")),
                PathBuf::from(f.at("Documents")),
            ],
            ..Default::default()
        };
        store::file(
            &f.db,
            &NewGrant {
                session_id: SESSION,
                task_id: None,
                host: "local",
                repo: "",
                capability: "fs_read",
                resource: "/planted",
                delta: &d,
                state: store::ACTIVE,
                decided_by: store::BY_POLICY,
                helper_reason: "",
                decision_note: "",
                expires_at: None,
            },
            2,
        )
        .unwrap();
        let got = launch_delta(
            &f.db,
            &AgentHostConfig::default(),
            SESSION,
            Some(&TestPaths(f.home.clone())),
            10,
        );
        assert!(got.reveal.is_empty(), "{:?}", got.reveal);
    }

    #[test]
    fn a_declined_request_is_not_asked_again_and_three_setbacks_stop_the_session() {
        let f = fixture(true);
        let Outcome::Pending { id } = ask(&f, Capability::Egress, "a.example.org") else {
            panic!("pending")
        };
        assert!(store::decide(&f.db, &id, store::DECLINED, 150, None).unwrap());
        assert_eq!(
            ask(&f, Capability::Egress, "a.example.org"),
            Outcome::Declined
        );
        for p in [f.at(".ssh"), f.at(".gnupg")] {
            assert!(matches!(
                ask(&f, Capability::FsRead, &p),
                Outcome::Refused(_)
            ));
        }
        assert_eq!(
            ask(&f, Capability::Egress, "b.example.org"),
            Outcome::Stopped
        );
    }

    #[test]
    fn another_session_does_not_inherit_a_grant() {
        let f = fixture(true);
        ask(&f, Capability::FsWrite, &f.at(".gradle"));
        assert!(
            store::delta_for_session(&f.db, "hs-2", 200)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn only_the_owners_binding_opts_a_session_in_and_a_task_tag_does_nothing() {
        use hq_db::harness_sessions_registry as registry;
        let f = fixture(false);
        f.db.with_conn(|c| {
            c.execute(
                "INSERT OR IGNORE INTO initiatives (id, space_id, name, slug, id_prefix) VALUES ('in-1', 'personal', 'Work', 'work', 'FR')",
                [],
            )?;
            let tags = ["grants:mobile".to_string()];
            let tagged = hq_db::tasks::NewTask {
                title: "Build",
                description: "d",
                created_by: "test",
                tags: &tags,
                ..Default::default()
            };
            hq_db::tasks::create_task(c, "tk-tagged", "in-1", &tagged)?;
            for id in ["hs-tag", "hs-bound"] {
                registry::insert(
                    c,
                    &hq_db::harness_sessions_registry::NewSession {
                        id,
                        harness: "codex",
                        label: "",
                        cwd: "/t",
                        mission_id: Some("tk-tagged"),
                        placement: hq_db::harness_sessions_registry::Placement {
                            host: "local",
                            agent_name: id,
                            workspace_id: "w",
                            pane_id: "p",
                        },
                        purpose: None,
                    },
                )?;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(
            profile_name(&f.db, "hs-tag"),
            None,
            "a tag a helper can write opts in nothing"
        );
        store::bind_profile(&f.db, "task:tk-tagged", "mobile", 5).unwrap();
        assert_eq!(profile_name(&f.db, "hs-tag").as_deref(), Some("mobile"));
        assert_eq!(profile_name(&f.db, "hs-missing"), None);
    }

    #[test]
    fn spellings_of_one_request_are_one_request_and_hidden_text_is_refused() {
        let f = fixture(true);
        let a = ask(&f, Capability::Egress, "Example.org");
        let b = ask(&f, Capability::Egress, "example.org:443");
        let (Outcome::Pending { id: x }, Outcome::Pending { id: y }) = (a, b) else {
            panic!("pending")
        };
        assert_eq!(x, y);
        let out = ask(
            &f,
            Capability::FsRead,
            &format!("{}/a\u{202e}b", f.home.display()),
        );
        assert!(matches!(out, Outcome::Refused(_)), "{out:?}");
    }

    #[test]
    fn a_repository_with_the_node_starter_launches_with_it_and_needs_no_restart() {
        use super::super::sandbox_access::{ALLOW_STARTER, apply_answer};
        use hq_db::harness_sessions_registry as registry;
        let f = fixture(false);
        let repo = f.home.join("repo");
        let repo_str = repo.to_string_lossy().into_owned();
        // One earlier helper's request, answered with "allow Node tools for this repository".
        let id = store::file(
            &f.db,
            &NewGrant {
                session_id: SESSION,
                task_id: None,
                host: "local",
                repo: &repo_str,
                capability: "egress",
                resource: "registry.npmjs.org:443",
                delta: &SandboxDelta::default(),
                state: store::PENDING,
                decided_by: store::BY_SYSTEM,
                helper_reason: "",
                decision_note: "",
                expires_at: None,
            },
            1,
        )
        .unwrap();
        let item =
            ValueItem::new(SOURCE, ValueKind::ActionNeeded, "t", "b").with_dedup_key(key_for(&id));
        value_items::insert(&f.db, &item).unwrap();
        assert!(apply_answer(&f.db, &item.id, ALLOW_STARTER, Some("node-build"), 5).unwrap() > 0);
        // A new helper in a worktree of the same repository, with no request of its own.
        let wt = f.home.join("HQ/worktrees/repo/hs-new");
        let wt_str = wt.to_string_lossy().into_owned();
        f.db.with_conn(|c| {
            hq_db::session_checkouts::record(
                c,
                &hq_db::session_checkouts::NewCheckout {
                    session_id: "hs-new",
                    folder: &wt_str,
                    worktree: Some(&wt_str),
                    repo: Some(&repo_str),
                    branch: Some("work"),
                    detached: None,
                    owns: &[],
                    head: None,
                },
            )?;
            registry::insert(
                c,
                &hq_db::harness_sessions_registry::NewSession {
                    id: "hs-new",
                    harness: "codex",
                    label: "",
                    cwd: &wt_str,
                    mission_id: None,
                    placement: hq_db::harness_sessions_registry::Placement {
                        host: "local",
                        agent_name: "hs-new",
                        workspace_id: "w",
                        pane_id: "p",
                    },
                    purpose: None,
                },
            )
        })
        .unwrap();
        let cfg = AgentHostConfig::default();
        let delta = launch_delta(&f.db, &cfg, "hs-new", Some(&TestPaths(f.home.clone())), 10);
        assert!(delta.loopback_ephemeral);
        for host in [
            "registry.npmjs.org",
            "registry.yarnpkg.com",
            "fonts.googleapis.com",
            "fonts.gstatic.com",
        ] {
            assert!(delta.allow.contains(&(host.to_string(), 443)), "{host}");
        }
        let plan = crate::agent_host::sandbox::extend_plan(
            crate::agent_host::sandbox::strict_plan(&cfg),
            &delta,
            "codex",
        );
        let allow = plan["allow"].as_array().unwrap();
        assert!(allow.iter().any(|r| r["host"] == "fonts.gstatic.com"));
        assert!(
            allow
                .iter()
                .any(|r| r["host"] == "127.0.0.1" && r["port_ranges"].is_array())
        );
        let closed: Vec<u64> = plan["loopback_except"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_u64)
            .collect();
        for port in hq_core::grants::PROTECTED_LOCAL_PORTS {
            assert!(closed.contains(&u64::from(*port)), "{port} stays closed");
        }
        // Nothing is owed: the launch already carries it.
        assert!(matches!(
            plan_restart(&Arc::new(f.db), "hs-new"),
            Restart::NotDue
        ));
    }

    #[test]
    fn a_launch_rechecks_stored_paths_and_adds_nothing_without_a_view_of_the_host() {
        let f = fixture(true);
        let d = SandboxDelta {
            writable: vec![f.home.join(".ssh/x"), f.home.join("ok")],
            loopback_ports: vec![0, 5037],
            ..Default::default()
        };
        store::file(
            &f.db,
            &NewGrant {
                session_id: SESSION,
                task_id: None,
                host: "local",
                repo: "",
                capability: "fs_write",
                resource: "/planted",
                delta: &d,
                state: store::ACTIVE,
                decided_by: store::BY_POLICY,
                helper_reason: "",
                decision_note: "",
                expires_at: None,
            },
            2,
        )
        .unwrap();
        let cfg = AgentHostConfig::default();
        let got = launch_delta(&f.db, &cfg, SESSION, Some(&TestPaths(f.home.clone())), 10);
        // The home of this machine differs from the fixture's, so nothing under the fixture
        // home is a credential here; what matters is the port and that a remote host gets none.
        assert!(!got.loopback_ports.contains(&0));
        assert!(launch_delta(&f.db, &cfg, SESSION, None, 10).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_granted_folder_swapped_for_a_link_is_not_carried_to_the_next_start() {
        let f = fixture(true);
        let (scratch, private) = (f.home.join("scratch"), f.home.join("Documents"));
        for d in [&scratch, &private] {
            std::fs::create_dir_all(d).unwrap();
        }
        let scratch = scratch.canonicalize().unwrap();
        let d = SandboxDelta {
            writable: vec![scratch.clone()],
            ..Default::default()
        };
        store::file(
            &f.db,
            &NewGrant {
                session_id: SESSION,
                task_id: None,
                host: "local",
                repo: "",
                capability: "fs_write",
                resource: &scratch.to_string_lossy(),
                delta: &d,
                state: store::ACTIVE,
                decided_by: store::BY_POLICY,
                helper_reason: "",
                decision_note: "",
                expires_at: None,
            },
            2,
        )
        .unwrap();
        let cfg = AgentHostConfig::default();
        let paths = hq_core::grants::LocalPaths;
        let carried = || launch_delta(&f.db, &cfg, SESSION, Some(&paths), 10).writable;
        assert_eq!(carried(), vec![scratch.clone()]);
        std::fs::remove_dir(&scratch).unwrap();
        std::os::unix::fs::symlink(&private, &scratch).unwrap();
        assert!(carried().is_empty());
    }

    fn item_id(f: &Fixture, grant: &str) -> String {
        f.db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT id FROM value_items WHERE dedup_key = ?1",
                [key_for(grant)],
                |r| r.get::<_, String>(0),
            )?)
        })
        .unwrap()
    }

    #[test]
    fn the_owners_yes_activates_the_request_once_and_the_no_declines_it() {
        let f = fixture(true);
        let Outcome::Pending { id } = ask(&f, Capability::Egress, "example.org") else {
            panic!("pending")
        };
        assert!(value_items::approve_by_id(&f.db, &item_id(&f, &id)).unwrap());
        let again = ask(&f, Capability::Egress, "example.org");
        assert_eq!(again, Outcome::Approved { id: id.clone() });
        assert!(
            store::restart_due(&f.db, SESSION).unwrap(),
            "the answer makes a restart due"
        );
        let d = store::delta_for_session(&f.db, SESSION, 200).unwrap();
        assert_eq!(d.allow, vec![("example.org".to_string(), 443)]);
        let third = ask(&f, Capability::Egress, "example.org");
        assert_eq!(third, Outcome::Approved { id });

        let Outcome::Pending { id: no } = ask(&f, Capability::Egress, "other.org") else {
            panic!("pending")
        };
        assert!(value_items::dismiss_by_id(&f.db, &item_id(&f, &no)).unwrap());
        assert_eq!(ask(&f, Capability::Egress, "other.org"), Outcome::Declined);
        assert_eq!(
            store::delta_for_session(&f.db, SESSION, 200)
                .unwrap()
                .allow
                .len(),
            1
        );
    }

    /// One sweep's view of a session whose agent is in `status`.
    fn sweep(f: &Fixture, status: AgentStatus) -> Option<FollowUp> {
        settle_pending(&f.db, SESSION, 200).unwrap();
        follow_up(&f.db, SESSION, status).unwrap()
    }

    #[test]
    fn a_restart_that_lost_hq_tools_is_told_apart_from_one_that_kept_them() {
        assert_eq!(
            tools_gap(&json!({"session_id": "s", "resumed": true})),
            None
        );
        assert_eq!(tools_gap(&json!({"hq_tools_connected": true})), None);
        assert_eq!(
            tools_gap(&json!({"hq_tools_connected": false, "hq_tools_gap": "host too old"})),
            Some("host too old")
        );
        assert!(tools_gap(&json!({"hq_tools_connected": false})).is_some());
    }

    #[test]
    fn an_owner_answer_is_applied_once_the_helper_is_idle_without_it_asking_again() {
        let f = fixture(true);
        let Outcome::Pending { id } = ask(&f, Capability::Egress, "example.org") else {
            panic!("pending")
        };
        assert_eq!(sweep(&f, AgentStatus::Idle), None, "nothing answered yet");
        assert!(value_items::approve_by_id(&f.db, &item_id(&f, &id)).unwrap());
        assert_eq!(
            sweep(&f, AgentStatus::Working),
            None,
            "a busy helper is not interrupted"
        );
        assert_eq!(
            store::get(&f.db, &id).unwrap().unwrap().state,
            store::ACTIVE,
            "the answer is recorded while it works, so it cannot lapse"
        );
        assert_eq!(store::sessions_awaiting(&f.db, 200).unwrap(), [SESSION]);
        assert_eq!(sweep(&f, AgentStatus::Idle), Some(FollowUp::Restart));
        store::clear_restart_due(&f.db, SESSION).unwrap();
        assert!(store::sessions_awaiting(&f.db, 200).unwrap().is_empty());
        store::set_restart_due(&f.db, SESSION).unwrap();
        assert_eq!(sweep(&f, AgentStatus::Idle), Some(FollowUp::Restart));
        store::clear_restart_due(&f.db, SESSION).unwrap();

        let Outcome::Pending { id: no } = ask(&f, Capability::Egress, "other.org") else {
            panic!("pending")
        };
        assert!(value_items::dismiss_by_id(&f.db, &item_id(&f, &no)).unwrap());
        assert_eq!(sweep(&f, AgentStatus::Idle), Some(FollowUp::TellDeclined));
        let note = decline_note(&f.db, SESSION).unwrap().unwrap();
        assert!(note.contains("egress other.org:443"), "{note}");
        assert_eq!(sweep(&f, AgentStatus::Idle), None, "told once");
        assert!(store::sessions_awaiting(&f.db, 200).unwrap().is_empty());
    }

    #[test]
    fn access_the_owner_takes_back_restarts_the_helper_without_it_once_it_is_idle() {
        let f = fixture(true);
        let Outcome::Approved { id } = ask(&f, Capability::FsWrite, &f.at(".gradle")) else {
            panic!("approved")
        };
        let launch = || {
            launch_delta(
                &f.db,
                &AgentHostConfig::default(),
                SESSION,
                Some(&TestPaths(f.home.clone())),
                200,
            )
        };
        assert!(!launch().writable.is_empty(), "it runs with the folder");
        assert_eq!(sweep(&f, AgentStatus::Idle), None);
        assert!(store::revoke(&f.db, &id, 300).unwrap());
        assert_eq!(sweep(&f, AgentStatus::Working), None, "its turn is not cut");
        assert_eq!(sweep(&f, AgentStatus::Idle), Some(FollowUp::TakeBack));
        assert!(launch().writable.is_empty(), "the next start is without it");
        assert_eq!(
            sweep(&f, AgentStatus::Idle),
            None,
            "one restart, not a loop"
        );
    }

    #[test]
    fn a_decline_the_tool_settled_is_still_told_and_a_launch_leaves_no_restart_owed() {
        let f = fixture(true);
        let Outcome::Pending { id: no } = ask(&f, Capability::Egress, "a.example.org") else {
            panic!("pending")
        };
        assert!(value_items::dismiss_by_id(&f.db, &item_id(&f, &no)).unwrap());
        // Another request settles the first on its way through, and its reply never mentions it.
        let out = ask(&f, Capability::FsWrite, &f.at(".gradle"));
        assert!(matches!(out, Outcome::Approved { .. }), "{out:?}");
        assert!(store::restart_due(&f.db, SESSION).unwrap());
        launch_delta(
            &f.db,
            &AgentHostConfig::default(),
            SESSION,
            Some(&TestPaths(f.home.clone())),
            200,
        );
        assert!(!store::restart_due(&f.db, SESSION).unwrap());
        assert_eq!(sweep(&f, AgentStatus::Idle), Some(FollowUp::TellDeclined));
    }

    #[test]
    fn a_new_rule_answers_requests_already_waiting_but_never_overrides_a_no() {
        let f = fixture(false);
        let Outcome::Pending { id: waiting } = ask(&f, Capability::Egress, "pub.dev") else {
            panic!("pending")
        };
        let Outcome::Pending { id: refused } = ask(&f, Capability::Egress, "example.org") else {
            panic!("pending")
        };
        assert!(value_items::dismiss_by_id(&f.db, &item_id(&f, &refused)).unwrap());
        let repo = format!("{}{}", store::REPO_SCOPE, f.cwd.display());
        for host in ["pub.dev:443", "example.org:443"] {
            store::add_rule(&f.db, &repo, "egress", host, "x", 1, None).unwrap();
        }
        let asker = Asker {
            session: SESSION,
            cwd: &f.cwd,
            task: Some("t1"),
            host: "local",
            auto: None,
        };
        approve_covered(&f.db, &TestPaths(f.home.clone()), &asker, 200).unwrap();
        let state = |id: &str| store::get(&f.db, id).unwrap().unwrap().state;
        assert_eq!(state(&waiting), store::ACTIVE);
        assert_eq!(state(&refused), store::PENDING, "left for the no to settle");
        assert!(store::restart_due(&f.db, SESSION).unwrap());
        assert_eq!(
            value_items::count_waiting_with_prefix(&f.db, KEY_PREFIX).unwrap(),
            0
        );
    }

    #[test]
    fn a_standing_repo_rule_approves_what_it_covers_without_asking_and_never_a_refusal() {
        let f = fixture(false);
        let repo = format!("{}{}", store::REPO_SCOPE, f.cwd.display());
        store::add_rule(
            &f.db,
            &repo,
            "fs_write",
            "~/.gradle",
            "starter mobile-dev",
            1,
            None,
        )
        .unwrap();
        store::add_rule(
            &f.db,
            &repo,
            "egress",
            "pub.dev:443",
            "starter mobile-dev",
            1,
            None,
        )
        .unwrap();
        // The rule's `~` means the session computer's home, so a cache under it is covered.
        let out = ask(&f, Capability::FsWrite, &f.at(".gradle/caches/x"));
        assert!(matches!(out, Outcome::Approved { .. }), "{out:?}");
        let out = ask(&f, Capability::Egress, "Pub.dev");
        assert!(matches!(out, Outcome::Approved { .. }), "{out:?}");
        let grants = store::for_session(&f.db, SESSION, 10).unwrap();
        assert!(
            grants
                .iter()
                .all(|g| g.decided_by == store::BY_POLICY && g.decision_note.starts_with("rule:"))
        );
        // Not covered: another host, and a sibling directory.
        assert!(matches!(
            ask(&f, Capability::Egress, "example.org"),
            Outcome::Pending { .. }
        ));
        assert!(matches!(
            ask(&f, Capability::FsWrite, &f.at(".gradlex")),
            Outcome::Pending { .. }
        ));
        // A rule naming a credential directory cannot open it.
        store::add_rule(&f.db, &repo, "fs_read", "~/.ssh", "oops", 2, None).unwrap();
        let out = ask(&f, Capability::FsRead, &f.at(".ssh/id_ed25519"));
        assert!(matches!(out, Outcome::Refused(_)), "{out:?}");
    }

    #[test]
    fn a_rule_for_another_repository_or_task_does_not_apply() {
        let f = fixture(false);
        store::add_rule(
            &f.db,
            "repo:/somewhere/else",
            "fs_write",
            "~/.gradle",
            "x",
            1,
            None,
        )
        .unwrap();
        store::add_rule(&f.db, "task:t-other", "fs_write", "~/.gradle", "x", 1, None).unwrap();
        assert!(matches!(
            ask(&f, Capability::FsWrite, &f.at(".gradle")),
            Outcome::Pending { .. }
        ));
    }

    /// A fixture where HQ answers routine requests: the helper's folder sits in a work folder.
    fn auto_fixture() -> Fixture {
        let mut f = fixture(false);
        let agent_host = AgentHostConfig {
            host_run_work_roots: vec![f.home.join("wt").to_string_lossy().into_owned()],
            ..Default::default()
        };
        f.auto = Some(AutoPolicy::of(&agent_host));
        f
    }

    #[test]
    fn hq_answers_a_registry_a_cache_and_a_scratch_folder_without_asking_anyone() {
        let f = auto_fixture();
        for (cap, what) in [
            (Capability::Egress, "registry.npmjs.org".to_string()),
            (Capability::Egress, "crates.io".to_string()),
            (Capability::FsWrite, f.at(".gradle/caches")),
            (Capability::FsWrite, "/tmp/hq-build".to_string()),
            (Capability::Loopback, "ephemeral".to_string()),
        ] {
            let out = ask(&f, cap, &what);
            assert!(matches!(out, Outcome::Approved { .. }), "{what}: {out:?}");
        }
        assert_eq!(
            value_items::count_waiting_with_prefix(&f.db, KEY_PREFIX).unwrap(),
            0,
            "nothing reached the owner's inbox"
        );
        let grants = store::for_session(&f.db, SESSION, 20).unwrap();
        assert!(
            grants
                .iter()
                .all(|g| g.decided_by == store::BY_POLICY && g.decision_note == AUTO_NOTE),
            "every one is logged as HQ's policy"
        );
        let d = store::delta_for_session(&f.db, SESSION, 200).unwrap();
        assert!(d.allow.iter().any(|(h, _)| h == "crates.io") && d.loopback_ephemeral);
    }

    #[test]
    fn what_the_policy_cannot_judge_still_goes_to_the_owner_and_secrets_never_do() {
        // Three requests wait at most, so each group gets a fresh session.
        let f = auto_fixture();
        for (cap, what) in [
            (Capability::Egress, "example.org".to_string()),
            (Capability::Egress, "169.254.169.254".to_string()),
            (Capability::FsWrite, f.at("Documents/Taxes")),
        ] {
            let out = ask(&f, cap, &what);
            assert!(matches!(out, Outcome::Pending { .. }), "{what}: {out:?}");
        }
        let f = auto_fixture();
        for (cap, what) in [
            (Capability::FsWrite, f.at("wt/app/.env")),
            (Capability::Loopback, "5037".to_string()),
            // A saved login is the owner's alone, whatever the policy says.
            (Capability::FsRead, f.at(".azure")),
        ] {
            let out = ask(&f, cap, &what);
            assert!(matches!(out, Outcome::Pending { .. }), "{what}: {out:?}");
        }
        let f = auto_fixture();
        for what in [f.at(".ssh/id_ed25519"), f.at(".aws/credentials")] {
            let out = ask(&f, Capability::FsRead, &what);
            assert!(matches!(out, Outcome::Refused(_)), "{what}: {out:?}");
        }
    }

    #[test]
    fn the_master_switch_and_the_owners_deny_list_put_the_owner_back_in_charge() {
        let mut f = auto_fixture();
        let mut host = f.auto.as_ref().unwrap().agent_host.clone();
        host.autonomy.deny_hosts = vec!["npmjs.org".into()];
        f.auto = Some(AutoPolicy::of(&host));
        assert!(matches!(
            ask(&f, Capability::Egress, "registry.npmjs.org"),
            Outcome::Pending { .. }
        ));
        assert!(matches!(
            ask(&f, Capability::Egress, "crates.io"),
            Outcome::Approved { .. }
        ));
        f.auto = None;
        assert!(matches!(
            ask(&f, Capability::Egress, "pypi.org"),
            Outcome::Pending { .. }
        ));
    }

    #[test]
    fn a_helper_outside_the_work_folders_gets_its_project_questions_asked() {
        let mut f = auto_fixture();
        f.cwd = f.home.join("Downloads/some-repo");
        assert!(matches!(
            ask(
                &f,
                Capability::FsWrite,
                &f.at("Downloads/some-repo/node_modules")
            ),
            Outcome::Pending { .. }
        ));
        // Registries and scratch are not about the folder, so they still go through.
        assert!(matches!(
            ask(&f, Capability::Egress, "crates.io"),
            Outcome::Approved { .. }
        ));
    }

    /// The chat's charter names a folder: a helper it drives asking for a path inside it is
    /// answered at once, and the note says so. A credential folder, a refusal, a host and a path
    /// outside the charter's folders are decided exactly as before.
    #[test]
    fn a_charter_folder_is_approved_without_a_card_and_nothing_wider() {
        let f = fixture(false);
        f.db.with_conn(|c| {
            hq_db::harness_sessions_registry::insert(
                c,
                &hq_db::harness_sessions_registry::NewSession {
                    id: SESSION,
                    harness: "codex",
                    label: "",
                    cwd: &f.cwd.to_string_lossy(),
                    mission_id: None,
                    placement: hq_db::harness_sessions_registry::Placement {
                        host: "local",
                        agent_name: SESSION,
                        workspace_id: "w",
                        pane_id: "p",
                    },
                    purpose: None,
                },
            )?;
            hq_db::harness_sessions_registry::watch_from_chat(c, SESSION, "t1", true)
        })
        .unwrap();
        let folder = f.home.join("proj/app");
        let charter = hq_core::charter::Charter::from_fields(hq_core::charter::Fields {
            goal: "Ship the app change",
            scope: hq_core::charter::Scope {
                folders: vec![folder.to_string_lossy().into_owned()],
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
        let now = chrono::Utc::now().timestamp();
        hq_db::charters::create(&f.db, "web:t1", &charter, now).unwrap();
        let out = ask(&f, Capability::FsWrite, &f.at("proj/app/.cache/tool"));
        assert!(matches!(out, Outcome::Approved { .. }), "{out:?}");
        let grants = store::for_session(&f.db, SESSION, 10).unwrap();
        let g = grants
            .iter()
            .find(|g| g.resource.ends_with(".cache/tool"))
            .expect("the grant is filed");
        assert_eq!(g.decided_by, store::BY_POLICY);
        assert_eq!(g.decision_note, super::super::charter_grants::NOTE);
        // A refusal stays a refusal, ahead of the charter.
        let out = ask(&f, Capability::FsRead, &f.at(".ssh/id_ed25519"));
        assert!(matches!(out, Outcome::Refused(_)), "{out:?}");
        // Not covered: another folder, a sibling sharing a prefix, a host.
        for (cap, res) in [
            (Capability::FsWrite, f.at("proj/other")),
            (Capability::FsWrite, f.at("proj/app2")),
            (Capability::Egress, "example.org".to_string()),
        ] {
            assert!(
                matches!(ask(&f, cap, &res), Outcome::Pending { .. }),
                "{res}"
            );
        }
    }
}
