//! The handover engine: read the outgoing session, decide ([`super::decide`]), then act in a fixed
//! order so a failure half way never loses work: save the packet on the task, commit what is dirty,
//! push, stop the outgoing session, start the next one on the same branch, move the chat to it.
//! Everything that touches a computer goes through [`World`], so the order and the guardrails are
//! tested without one.

use super::decide::{self, Cause, Checkout, Decision, HOP_WINDOW_SECS, Input, Path};
use super::{EDGE, brief};
use crate::harness_session::choose::Lane;
use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use hq_db::Database;
use hq_db::harness_sessions_registry::{self as registry, HarnessSessionRow};
use hq_db::tasks::{HandoverPacket, NewHandover, Outcome};
use serde_json::{Value, json};
use std::sync::Arc;

/// Event on the outgoing session: where the work went.
pub const EVENT_TO: &str = "handed_over";
/// Event on the incoming session: where the work came from.
pub const EVENT_FROM: &str = "handed_over_from";

/// What the engine needs from the outside.
#[async_trait]
pub trait World: Send + Sync {
    /// The computer the outgoing session runs on.
    fn host_name(&self) -> String;
    /// The helper lanes that could take the work, in the owner's routing order, with the reason
    /// each cannot (`Lane::unusable`). Never includes `hq-edge`.
    async fn lanes(&self) -> Vec<Lane>;
    /// A live look at the outgoing session's work. `None` when it cannot be read (the computer is
    /// gone).
    async fn inspect(&self, row: &HarnessSessionRow) -> Option<Looked>;
    /// Commits every changed file as a safety commit; returns the new head.
    async fn wip_commit(&self, row: &HarnessSessionRow) -> Result<String>;
    /// Pushes the branch (and keeps its one pull request); returns the pull request URL if known.
    async fn push(
        &self,
        row: &HarnessSessionRow,
        branch: &str,
        repo: &str,
    ) -> Result<Option<String>>;
    /// Stops the outgoing session and frees its branch.
    async fn stop(&self, row: &HarnessSessionRow) -> Result<()>;
    /// Starts the next session and returns its id.
    async fn start(&self, plan: &StartPlan) -> Result<String>;
}

/// What a look at the outgoing session found.
#[derive(Debug, Clone, Default)]
pub struct Looked {
    pub checkout: Option<Checkout>,
    pub branch: Option<String>,
    pub repo: Option<String>,
    pub pr_url: Option<String>,
    pub files_touched: Vec<String>,
    pub last_verification: Option<String>,
    /// For `hq-edge`: whether it has pushed its branch.
    pub edge_pushed: bool,
    /// The repository folder the outgoing session was started in, when it ran in a worktree of it.
    pub repo_folder: Option<String>,
}

/// Where and how the next session starts.
#[derive(Debug, Clone)]
pub struct StartPlan {
    pub harness: String,
    pub path: Path,
    pub task_id: String,
    pub packet: HandoverPacket,
    pub brief: String,
    pub label: String,
    /// The repository folder the next helper starts in: the outgoing session's repository (never
    /// its worktree, which is removed when it stops), or for `EdgeToLaptop` the folder the caller
    /// named.
    pub folder: String,
    /// A helper starts in a worktree on this branch, from this ref (`None`: the branch as it is).
    pub branch: Option<String>,
    pub from_ref: Option<String>,
    pub origin: String,
    pub owns: Vec<String>,
    pub policy: Option<String>,
}

/// What was asked.
#[derive(Debug, Clone)]
pub struct Request {
    pub session_id: String,
    /// The harness to hand to; `None` lets HQ pick the first lane that is not resting.
    pub to: Option<String>,
    pub cause: Cause,
    /// The repository (`owner/name`), when it cannot be read from the task.
    pub repo: Option<String>,
    /// Things the next helper must not try again, as the caller knows them.
    pub do_not_repeat: Vec<String>,
    pub grace_secs: i64,
    pub now: i64,
    /// Where `hq-edge` work goes back to: the owner's computer (a host name) and the repository
    /// folder on it. Both are needed for `EdgeToLaptop`; nothing is guessed.
    pub target_folder: Option<String>,
    /// The calling turn read outside text: the chat it watches from is not handed Drive.
    pub untrusted_turn: bool,
}

fn canon(name: &str) -> String {
    crate::harness_session::spec::canonical_name(name).to_string()
}

fn get_row(db: &Arc<Database>, id: &str) -> Result<HarnessSessionRow> {
    let key = id.to_string();
    db.with_conn(move |c| registry::get(c, &key))?
        .ok_or_else(|| anyhow!("no harness session '{id}'"))
}

/// The lane a handover would go to, or why none can take it. Lanes resting in `lane_health` are
/// never chosen, and one named by hand that is resting is refused rather than overridden.
pub fn pick_target(
    db: &Arc<Database>,
    lanes: &[Lane],
    from: &str,
    to: Option<&str>,
    cause: &Cause,
    from_host: &str,
    now: i64,
) -> Result<String> {
    // A lane-health read that fails is an error, never "not resting": the check exists to keep
    // work off a lane that is down.
    let resting = |host: &str, name: &str| -> Result<Option<String>> {
        let cooldown =
            hq_db::lane_health::active_for(db, host, &canon(name), now).map_err(|e| {
                anyhow!("could not read whether {name} is resting, so nothing was moved: {e:#}")
            })?;
        Ok(cooldown.map(|c| format!("{name} is resting ({}: {})", c.kind, c.reason)))
    };
    if let Some(to) = to.map(str::trim).filter(|t| !t.is_empty()) {
        let to = canon(to);
        if to == canon(from) {
            bail!("the work is already on {to}");
        }
        let host = if to == EDGE { "local" } else { from_host };
        if let Some(why) = resting(host, &to)? {
            bail!("{why}; pick another lane or wait for it");
        }
        if to != EDGE
            && let Some(l) = lanes.iter().find(|l| canon(&l.name) == to)
            && let Some(why) = &l.unusable
        {
            bail!(
                "{to} cannot take the work ({why}); pick another lane with `to`, or omit `to` and HQ picks one"
            );
        }
        return Ok(to);
    }
    if matches!(cause, Cause::HostLost { .. }) {
        return match resting("local", EDGE)? {
            Some(why) => bail!("{why}; the work stays paused"),
            None => Ok(EDGE.into()),
        };
    }
    let mut why_not = Vec::new();
    for lane in lanes {
        let name = canon(&lane.name);
        if name == canon(from) || name == EDGE {
            continue;
        }
        if let Some(w) = &lane.unusable {
            why_not.push(format!("{name} ({w})"));
            continue;
        }
        if let Some(w) = resting(from_host, &name)? {
            why_not.push(w);
            continue;
        }
        return Ok(name);
    }
    bail!(
        "no other lane can take it{}",
        match why_not.is_empty() {
            true => String::new(),
            false => format!(": {}", why_not.join(", ")),
        }
    )
}

fn task_of(db: &Arc<Database>, row: &HarnessSessionRow) -> Result<hq_db::tasks::Task> {
    let Some(id) = row.mission_id.clone() else {
        bail!(
            "session {} works on no task, so there is nothing to hand over to",
            row.id
        );
    };
    db.with_conn(move |c| hq_db::tasks::get_task(c, &id))?
        .ok_or_else(|| anyhow!("its task is gone"))
}

fn comment(db: &Arc<Database>, task: &str, text: String) {
    let task = task.to_string();
    let _ =
        db.with_conn(move |c| hq_db::tasks::add_comment(c, &task, "harness-session", &text, None));
}

fn patch_task(db: &Arc<Database>, task: &str, patch: hq_db::tasks::TaskPatch) {
    let task = task.to_string();
    let res = db.with_conn(move |c| {
        let ctx = hq_db::tasks::WriteCtx {
            actor: Some("hq-handover"),
            ..Default::default()
        };
        hq_db::tasks::update_task_as(c, &task, &patch, None, &ctx).map(|_| ())
    });
    if let Err(e) = res {
        tracing::warn!(error = %e, "could not update the task for a handover");
    }
}

fn audit(
    db: &Arc<Database>,
    task: &str,
    row: &HarnessSessionRow,
    to: Option<(&str, &str)>,
    path: Path,
    req: &Request,
    outcome: Outcome,
) {
    let trigger = if req.cause.is_automatic() {
        "auto"
    } else {
        "manual"
    };
    let sig = req.cause.error_sig().map(str::to_string);
    let (task, row_id, from_h) = (task.to_string(), row.id.clone(), canon(&row.harness));
    let (to_s, to_h) = (to.map(|t| t.0.to_string()), to.map(|t| t.1.to_string()));
    let (at, path) = (req.now, path.as_str());
    let res = db.with_conn(move |c| {
        hq_db::tasks::record_handover(
            c,
            &NewHandover {
                task_id: &task,
                from_session: &row_id,
                to_session: to_s.as_deref(),
                from_harness: &from_h,
                to_harness: to_h.as_deref(),
                path,
                trigger,
                outcome,
                error_sig: sig.as_deref(),
                at,
            },
        )
        .map(|_| ())
    });
    if let Err(e) = res {
        tracing::warn!(error = %e, "could not record a handover");
    }
}

/// Hands the work of `req.session_id` to the next session, or says why it did not.
pub async fn handover(db: &Arc<Database>, world: &dyn World, req: Request) -> Result<Value> {
    let row = get_row(db, &req.session_id)?;
    let task = task_of(db, &row)?;
    // An edge session that stopped to say a build needs the owner's computer has finished, but
    // its work is exactly what moves.
    let waiting_edge = super::super::edge::escalate::is_flagged_session(db, &row.id);
    if !waiting_edge
        && !matches!(
            row.status.as_str(),
            registry::STATUS_RUNNING | registry::STATUS_ORPHANED
        )
    {
        bail!("session {} is {}, not running", row.id, row.status);
    }
    let from = canon(&row.harness);
    let to = pick_target(
        db,
        &world.lanes().await,
        &from,
        req.to.as_deref(),
        &req.cause,
        &world.host_name(),
        req.now,
    )?;
    let path = Path::between(&from, &to);
    let mut looked = world.inspect(&row).await.unwrap_or_default();
    let heartbeat = {
        let id = row.id.clone();
        db.with_conn(move |c| hq_db::tasks::last_heartbeat(c, &id))?
    };
    // A computer that cannot be read is described by the last look at it.
    if looked.branch.is_none() {
        looked.branch = heartbeat.as_ref().and_then(|h| h.branch.clone());
    }
    let (hops, clash) = {
        let (t, sig, f) = (
            task.id.clone(),
            req.cause.error_sig().map(str::to_string),
            from.clone(),
        );
        let since = req.now - HOP_WINDOW_SECS;
        db.with_conn(move |c| {
            let hops = hq_db::tasks::automatic_moves_since(c, &t, since)?;
            let clash = match &sig {
                Some(s) => hq_db::tasks::same_error_elsewhere(c, &t, &f, s)?,
                None => false,
            };
            Ok((hops, clash))
        })?
    };
    let decision = decide::decide(&Input {
        path,
        cause: req.cause.clone(),
        checkout: looked.checkout.clone(),
        heartbeat: heartbeat.clone(),
        grace_secs: req.grace_secs,
        auto_hops_last_hour: hops,
        same_error_elsewhere: clash,
        edge_pushed: looked.edge_pushed,
    });
    match decision {
        Decision::Wait(why) => {
            Ok(json!({ "handover": "waiting", "why": why, "path": path.as_str() }))
        }
        Decision::Pause { waiting_on, why } => {
            patch_task(
                db,
                &task.id,
                hq_db::tasks::TaskPatch {
                    status: Some("blocked".into()),
                    blocked_reason: Some(Some(why.clone())),
                    waiting_on: Some(Some(waiting_on.clone())),
                    ..Default::default()
                },
            );
            comment(db, &task.id, format!("HQ paused this work: {why}."));
            audit(db, &task.id, &row, None, path, &req, Outcome::Paused);
            Ok(json!({
                "handover": "paused", "waiting_on": waiting_on, "why": why, "path": path.as_str(),
                "choice": "Wait for the computer to reconnect (nothing is lost), or ask for the handover anyway and accept that its unpushed work stays behind."
            }))
        }
        Decision::Block(why) => {
            patch_task(
                db,
                &task.id,
                hq_db::tasks::TaskPatch {
                    status: Some("blocked".into()),
                    blocked_reason: Some(Some(why.clone())),
                    ..Default::default()
                },
            );
            comment(
                db,
                &task.id,
                format!("HQ stopped handing this task on: {why}."),
            );
            audit(db, &task.id, &row, None, path, &req, Outcome::Blocked);
            Ok(json!({ "handover": "blocked", "why": why, "path": path.as_str() }))
        }
        Decision::Review(why) => {
            patch_task(
                db,
                &task.id,
                hq_db::tasks::TaskPatch {
                    status: Some("blocked".into()),
                    blocked_reason: Some(Some(format!("needs a person: {why}"))),
                    waiting_on: Some(Some("owner".into())),
                    ..Default::default()
                },
            );
            comment(
                db,
                &task.id,
                format!("HQ stopped this task for review: {why}."),
            );
            audit(db, &task.id, &row, None, path, &req, Outcome::Review);
            Ok(json!({ "handover": "review", "why": why, "path": path.as_str() }))
        }
        Decision::Go {
            wip_commit,
            push,
            head_sha,
        } => {
            go(
                db,
                world,
                &req,
                &Go {
                    row,
                    task,
                    to,
                    path,
                    looked,
                    wip_commit,
                    push,
                    head_sha,
                },
            )
            .await
        }
    }
}

struct Go {
    row: HarnessSessionRow,
    task: hq_db::tasks::Task,
    to: String,
    path: Path,
    looked: Looked,
    wip_commit: bool,
    push: bool,
    head_sha: Option<String>,
}

async fn go(db: &Arc<Database>, world: &dyn World, req: &Request, g: &Go) -> Result<Value> {
    let Go {
        row,
        task,
        to,
        path,
        looked,
        wip_commit,
        push,
        ..
    } = g;
    if *path == Path::EdgeToLaptop
        && !req.cause.is_automatic()
        && req
            .target_folder
            .as_deref()
            .is_none_or(|f| f.trim().is_empty())
    {
        let (host_name, task_id) = (world.host_name(), task.id.clone());
        let known = db
            .with_conn(move |c| {
                hq_db::session_checkouts::find_repo_folder_on_host(c, &host_name, &task_id, None)
            })
            .ok()
            .flatten();
        if known.is_none() {
            bail!(
                "handing hq-edge work back to a helper needs the repository folder on the owner's computer: pass `folder` (and `to_host` when it is not the default host). Nothing was moved."
            );
        }
    }
    let mut head = g.head_sha.clone();
    let mut wip = None;
    // Commit and push first: if either fails, the outgoing session is still running and nothing
    // moved.
    if *wip_commit {
        let sha = world.wip_commit(row).await.map_err(|e| {
            anyhow!("could not save the uncommitted work, so nothing was moved: {e:#}")
        })?;
        head = Some(sha.clone());
        wip = Some(sha);
    }
    let branch = looked.branch.clone();
    let mut pr_url = looked.pr_url.clone();
    if *push {
        let (Some(b), Some(r)) = (
            branch.as_deref(),
            looked.repo.as_deref().or(req.repo.as_deref()),
        ) else {
            bail!("pushing needs the branch and the repository; pass `repo`");
        };
        let url = world
            .push(row, b, r)
            .await
            .map_err(|e| anyhow!("could not push {b}, so nothing was moved: {e:#}"))?;
        pr_url = url.or(pr_url);
    }
    let repo = looked.repo.clone().or_else(|| req.repo.clone());
    if *to == EDGE || *path == Path::EdgeToLaptop {
        if *to == EDGE && repo.is_none() {
            bail!("hq-edge needs the repository: pass `repo` (owner/name)");
        }
        if *to == EDGE && !branch.as_deref().is_some_and(|b| b.starts_with("hq/")) {
            bail!(
                "hq-edge continues an hq/ branch only; this work is on {}",
                branch.as_deref().unwrap_or("no branch")
            );
        }
    }
    // The packet is saved before anything is stopped.
    let prior = {
        let t = task.id.clone();
        db.with_conn(move |c| hq_db::tasks::latest_handover_packet(c, &t))?
            .map(|(_, p)| p)
    };
    let checkpoint = {
        let t = task.id.clone();
        db.with_conn(move |c| hq_db::tasks::latest_checkpoint(c, &t))?
    };
    let acceptance =
        crate::harness_session::handoff::acceptance_of(&task.description).unwrap_or_default();
    let mut do_not_repeat = prior.map(|p| p.do_not_repeat).unwrap_or_default();
    do_not_repeat.extend(req.do_not_repeat.iter().cloned());
    if let Cause::Requested { kind, .. } | Cause::LaneFailure { kind, .. } = &req.cause {
        do_not_repeat.push(format!(
            "the {} lane stopped because of {kind}",
            canon(&row.harness)
        ));
    }
    do_not_repeat.dedup();
    let c = looked.checkout.clone();
    let mut files = checkpoint
        .as_ref()
        .map(|c| c.files.clone())
        .unwrap_or_default();
    files.extend(looked.files_touched.iter().cloned());
    files.dedup();
    let packet = HandoverPacket {
        from_session: row.id.clone(),
        from_host: row.host.clone(),
        from_harness: canon(&row.harness),
        reason: req.cause.reason(),
        repo,
        branch: branch.clone(),
        head_sha: head
            .clone()
            .or_else(|| c.as_ref().map(|c| c.head_sha.clone())),
        pr_url,
        dirty_state: hq_db::tasks::DirtyState {
            files: c.as_ref().map_or(0, |c| c.dirty_files),
            ahead: c.as_ref().map_or(0, |c| c.ahead),
            wip_commit: wip,
        },
        completed: checkpoint.iter().map(|c| c.summary.clone()).collect(),
        remaining_acceptance: acceptance
            .lines()
            .map(|l| {
                l.trim()
                    .trim_start_matches(['-', '*', ' '])
                    .trim()
                    .to_string()
            })
            .filter(|l| !l.is_empty())
            .collect(),
        files_touched: files,
        last_verification: looked.last_verification.clone(),
        do_not_repeat,
    }
    .cleaned();
    {
        let (t, id, p) = (task.id.clone(), row.id.clone(), packet.clone());
        db.with_conn(move |c| {
            hq_db::tasks::add_handover_checkpoint(c, &t, None, &format!("handover:{id}"), &p)
        })?;
    }
    let thread = row.owner_thread.clone();
    let was_driving = row.drive;
    match world.stop(row).await {
        Ok(()) => {}
        // Its computer is gone: nothing can be closed there, and the work is on the remote.
        Err(e) if matches!(req.cause, Cause::HostLost { .. }) => {
            tracing::info!(session = %row.id, error = %e, "outgoing session could not be closed; marking it stopped");
            let id = row.id.clone();
            db.with_conn(move |c| registry::set_status(c, &id, registry::STATUS_STOPPED))?;
        }
        Err(e) => bail!("could not stop {}, so nothing was moved: {e:#}", row.id),
    }
    let folder = if *path == Path::EdgeToLaptop {
        match req
            .target_folder
            .as_deref()
            .map(str::trim)
            .filter(|f| !f.is_empty())
        {
            Some(given) => given.to_string(),
            None => {
                let (host_name, task_id, repo_name) =
                    (world.host_name(), task.id.clone(), packet.repo.clone());
                db.with_conn(move |c| {
                    hq_db::session_checkouts::find_repo_folder_on_host(
                        c,
                        &host_name,
                        &task_id,
                        repo_name.as_deref(),
                    )
                })
                .ok()
                .flatten()
                .unwrap_or_default()
            }
        }
    } else {
        // `row.cwd` can be the worktree this stop removes; the repository it came from stays.
        looked
            .repo_folder
            .clone()
            .unwrap_or_else(|| row.cwd.clone())
    };
    let plan = StartPlan {
        harness: to.clone(),
        path: *path,
        task_id: task.id.clone(),
        brief: brief::render(task, &packet, to),
        packet: packet.clone(),
        label: row.label.clone(),
        folder,
        branch: packet.branch.clone(),
        // A laptop helper after the edge starts from what was pushed, in a worktree of its own.
        from_ref: (*path == Path::EdgeToLaptop)
            .then(|| packet.branch.as_ref().map(|b| format!("origin/{b}")))
            .flatten(),
        origin: row.origin.clone(),
        owns: Vec::new(),
        policy: None,
    };
    let new_id = match world.start(&plan).await {
        Ok(id) if !id.is_empty() => id,
        other => {
            // The work is safe on the branch and in the packet; say so rather than start nothing
            // silently.
            let why = other
                .err()
                .map_or("no session id came back".to_string(), |e| format!("{e:#}"));
            patch_task(
                db,
                &task.id,
                hq_db::tasks::TaskPatch {
                    status: Some("blocked".into()),
                    blocked_reason: Some(Some(format!(
                        "the work was saved on {} and its handover packet, but the next helper did not start: {why}",
                        packet.branch.as_deref().unwrap_or("its branch")
                    ))),
                    ..Default::default()
                },
            );
            bail!(
                "the outgoing session was stopped and its work saved, but {to} did not start: {why}"
            );
        }
    };
    rebind(
        db,
        row,
        &new_id,
        thread.as_deref(),
        was_driving && !req.untrusted_turn,
        &packet,
        to,
    )?;
    audit(
        db,
        &task.id,
        row,
        Some((&new_id, to)),
        *path,
        req,
        Outcome::Moved,
    );
    if crate::harness_session::edge::is_edge(row) {
        let id = row.id.clone();
        let _ = db.with_conn(move |c| {
            hq_db::edge_sessions::set_phase(
                c,
                &id,
                crate::harness_session::edge::phase::Phase::HandedOver.as_str(),
            )
        });
    }
    let line = format!(
        "HQ handed this work from {} to {to} (session {new_id}) on {}; same branch{}, same pull request.",
        canon(&row.harness),
        packet.branch.as_deref().unwrap_or("its branch"),
        if *path == Path::SameHost {
            " and worktree"
        } else {
            ""
        }
    );
    comment(db, &task.id, format!("{line} Reason: {}.", packet.reason));
    Ok(json!({
        "handover": "moved",
        "path": path.as_str(),
        "from_session": row.id,
        "to_session": new_id,
        "to_harness": to,
        "branch": packet.branch,
        "head_sha": packet.head_sha,
        "pr_url": packet.pr_url,
        "wip_commit": packet.dirty_state.wip_commit,
        "chat": thread,
        "line": line,
    }))
}

/// Moves the watching chat and the Watching drawer to the new session and leaves one wake so the
/// chat hears a single plain line (no model turn).
fn rebind(
    db: &Arc<Database>,
    old: &HarnessSessionRow,
    new_id: &str,
    thread: Option<&str>,
    drive: bool,
    packet: &HandoverPacket,
    to: &str,
) -> Result<()> {
    // `hq-edge` is never driven (spawn and control keep that invariant): its chat only watches.
    let drive = drive && to != EDGE;
    let (old_id, new, thread) = (
        old.id.clone(),
        new_id.to_string(),
        thread.map(str::to_string),
    );
    let from_detail = json!({
        "from": old.id, "harness_from": canon(&old.harness), "reason": packet.reason,
        "branch": packet.branch, "pr_url": packet.pr_url,
    })
    .to_string();
    let to_detail = json!({ "to": new_id, "harness_to": to, "reason": packet.reason }).to_string();
    db.with_conn(move |c| {
        registry::record_event(c, &new, EVENT_FROM, "hq", Some(&from_detail))?;
        registry::record_event(c, &old_id, EVENT_TO, "hq", Some(&to_detail))?;
        if let Some(t) = &thread {
            registry::set_owner(c, &old_id, None)?;
            // `hq-edge` is never driven (spawn and control keep that invariant): its chat only watches.
            registry::watch_from_chat(c, &new, t, drive)?;
            registry::set_wake(c, &new, registry::WAKE_HANDED_OVER)?;
        }
        Ok(())
    })
}

/// The plain line the chat gets when `row` took over work.
pub fn handed_over_line(db: &Arc<Database>, row: &HarnessSessionRow) -> Option<String> {
    let id = row.id.clone();
    let events = db
        .with_conn(move |c| registry::list_events(c, &id, 500))
        .ok()?;
    let detail: Value = events
        .iter()
        .rev()
        .find(|e| e.kind == EVENT_FROM)
        .and_then(|e| e.detail.as_deref())
        .and_then(|d| serde_json::from_str(d).ok())?;
    let from = detail["harness_from"]
        .as_str()
        .unwrap_or("the earlier helper");
    let why = match detail["reason"].as_str().unwrap_or("manual") {
        "quota" => "it ran into a usage or rate limit",
        "auth" => "its sign-in was refused",
        "stalled" => "it stopped making progress",
        "host_lost" => "its computer went offline",
        "local_build_needed" => "it needed a build only your computer can run",
        _ => "the work was handed over",
    };
    let pr = detail["pr_url"]
        .as_str()
        .map_or(String::new(), |u| format!(" ({u})"));
    Some(format!(
        "**HQ handed the work to {} (session `{}`).** {from}: {why}. The branch and its one pull request{pr} carry on unchanged. Nothing is needed from you.",
        row.harness, row.id
    ))
}
