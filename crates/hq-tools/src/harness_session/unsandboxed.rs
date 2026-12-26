//! Starting a helper with its sandbox off, only after the owner approved that exact start.
//!
//! `harness_session_spawn` takes `sandbox: "off"` and a `sandbox_reason`. The call is in the
//! always-ask class (`hq-agent`'s `always_ask_reason`): in the owner's chat it waits for an
//! approval card bound to the exact arguments, and a turn with nobody to ask (Drive, a watch, a
//! follow-up) never runs it. After a spent approval the governance layer sets
//! [`MARKER_ARG`] to the call's argument digest; the tool starts nothing unsandboxed without it.
//! Native sessions drop every `_hq_*` key a model sent and the MCP gateway drops every
//! `_hq_native_*` key a caller sent, so neither can forge it.
//!
//! Two levels. `"off"` is the open profile with the saved logins visible
//! (`agent_host::sandbox::unsandboxed_plan`): HQ's own tokens, `~/.hq` and the vault database stay
//! walled. `"none"` is the host's `mode: none`, with nothing walled, and has its own louder card,
//! its own config switch and a shorter lifetime.
//!
//! The approval is kept as an event on the session ([`EVENT_APPROVED`]) and is read again by that
//! session's id at every launch, so a resume keeps it until it expires or is ended
//! ([`EVENT_ENDED`]). A helper this session starts never reads it: it is not inherited.

use crate::agent_host::Lift;
use anyhow::Result;
use hq_core::config::AgentHostConfig;
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use serde_json::{Value, json};
use std::future::Future;
use std::sync::{Arc, Mutex};

pub const SPAWN_TOOL: &str = "harness_session_spawn";
/// The spawn argument. `"off"` and `"none"` ask for this; `"on"` and no value are the normal
/// sandbox.
pub const ARG: &str = "sandbox";
/// Why the helper needs it, in the model's words, shown on the card as such.
pub const REASON_ARG: &str = "sandbox_reason";
/// Set by the governance layer after the owner approved exactly this call; never by a caller.
pub const MARKER_ARG: &str = "_hq_native_sandbox_off";
pub const EVENT_APPROVED: &str = "unsandboxed_approved";
pub const EVENT_ENDED: &str = "unsandboxed_ended";
/// The approval was taken back while its helper could not be stopped (its computer was asleep or
/// off). It counts for nothing from here on, and the sweep keeps trying to stop the helper.
pub const EVENT_TAKEN_BACK: &str = "unsandboxed_taken_back";
const MAX_REASON_CHARS: usize = 300;

/// What the owner is told when the chat has read outside text, on the first lines of the card.
pub const TAINT_NOTE: &str = "This chat has read text from outside HQ (a web page, an email or a file). Text like that can contain instructions that are not yours. Check that this request is what you asked for before you approve it.";

/// How far the call asks to lift the sandbox, if it does.
pub fn level(args: &Value) -> Option<Lift> {
    let v = args.get(ARG).and_then(Value::as_str)?.trim();
    match v.to_ascii_lowercase().as_str() {
        "off" => Some(Lift::Wide),
        "none" => Some(Lift::Full),
        _ => None,
    }
}

/// Whether the call asks for the sandbox to be lifted at all.
pub fn requested(args: &Value) -> bool {
    level(args).is_some()
}

pub fn word(level: Lift) -> &'static str {
    match level {
        Lift::Wide => "off",
        Lift::Full => "none",
    }
}

fn text<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

/// Text that cannot hide anything on a card: no control characters and no invisible or
/// direction-changing ones.
fn plain(s: &str) -> bool {
    !s.chars().any(|c| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
    })
}

/// Why this call may not be asked about at all, or `None` when the owner may be asked. Checked
/// before any card is made and again in the tool, so a refusal never costs the owner an approval.
pub fn refusal(args: &Value, cfg: &AgentHostConfig) -> Option<String> {
    if let Some(v) = args.get(ARG).filter(|v| !v.is_null()) {
        let ok = v.as_str().is_some_and(|s| {
            matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "on" | "off" | "none"
            )
        });
        if !ok {
            return Some("sandbox takes \"off\", \"none\" or \"on\".".into());
        }
    }
    let level = level(args)?;
    if !cfg.unsandboxed.enabled {
        return Some(
            "Starting a helper without its sandbox is turned off (agent_host.unsandboxed.enabled). Start it normally, or ask the owner to turn it on.".into(),
        );
    }
    if level == Lift::Full && !cfg.unsandboxed.full_enabled {
        return Some(
            "Starting a helper with no sandbox at all is turned off (agent_host.unsandboxed.full_enabled). Use sandbox \"off\", or ask the owner to turn it on.".into(),
        );
    }
    // A helper, a connector, the handoff key and a team all start helpers on behalf of someone
    // else. None of them may ask for a wider sandbox than their own, whatever a marker says. The
    // one exception is a connector on a computer the owner listed in `trusted_hosts`.
    let others = [
        super::FROM_SESSION_ARG,
        super::CALLER_SESSION_ARG,
        super::SPAWNED_SESSION_ARG,
        super::HANDOFF_SCOPE_ARG,
        super::TASKS_SCOPE_ARG,
        "team",
    ];
    let set = |k: &str| {
        args.get(k)
            .is_some_and(|v| !v.is_null() && v.as_str().is_none_or(|s| !s.trim().is_empty()))
    };
    if others.iter().any(|k| set(k)) || (set(super::CONNECTOR_ARG) && !trusted(args, cfg)) {
        return Some(
            "A helper started by a helper, a team or a connector always runs in its normal sandbox. Only the owner's own chat can start one without it, or a connector on a computer the owner trusts (agent_host.unsandboxed.trusted_hosts).".into(),
        );
    }
    let reason = text(args, REASON_ARG);
    if reason.is_empty() || reason.chars().count() > MAX_REASON_CHARS || !plain(reason) {
        return Some(format!(
            "Give sandbox_reason: one plain line, at most {MAX_REASON_CHARS} characters, saying what the helper needs that its sandbox blocks. The owner reads it on the approval card."
        ));
    }
    let harness = text(args, "harness");
    if harness.is_empty() || super::choose::is_auto(harness) {
        return Some(
            "Name the harness for an unsandboxed start (not auto): the owner approves that agent, and a fallback to another one would not be what they saw.".into(),
        );
    }
    if text(args, "policy").eq_ignore_ascii_case("none") {
        return Some(
            "An unsandboxed helper runs under a command policy (builder by default); policy none is not allowed with it. Leave the policy out, or pick another one.".into(),
        );
    }
    None
}

/// Whether the call names a computer the owner trusts to run unsandboxed helpers without a card.
/// The computer must be named: HQ never picks one for an unsandboxed start.
pub fn trusted(args: &Value, cfg: &AgentHostConfig) -> bool {
    cfg.unsandboxed.trusts(text(args, "host"))
}

/// How long a start on a trusted computer lasts. Such a computer has no sandbox to fall back to,
/// so the helper gets the longest an approval may last.
pub fn trusted_lifetime_secs() -> i64 {
    i64::from(hq_core::config::UNSANDBOXED_MAX_HOURS) * 3600
}

/// Whether the owner approved exactly this call: the marker governance sets after a spent
/// approval carries the digest of the arguments it approved.
pub fn authorised(args: &Value) -> bool {
    args.get(MARKER_ARG)
        .and_then(Value::as_str)
        .is_some_and(|m| m == hq_core::approval_key::args_digest(args))
}

/// The card's account of what an unsandboxed start means, built from the arguments and the
/// config, never from anything the model says about itself beyond its stated reason.
pub fn describe(args: &Value) -> Option<String> {
    let level = level(args)?;
    let cfg = super::agent_host_config();
    let shown = |key: &str, none: &str| {
        let v = text(args, key);
        if v.is_empty() {
            none.to_string()
        } else {
            v.to_string()
        }
    };
    let worktree = match args.get("worktree").filter(|w| !w.is_null()) {
        Some(_) => "in the worktree you named".to_string(),
        None => "in a git worktree of its own, a copy on a new `hq/` branch, so your folder is not edited in place".to_string(),
    };
    let (head, reach, hours) = match level {
        Lift::Wide => (
            "This starts a coding helper with its sandbox OFF.",
            "It can read and change any file your user can, use any saved login it finds there (for example az, gh, ssh, kube, and the token files npm and git keep), and reach any network host. \
             A change it makes to a login, such as `az account set`, is a change to yours. \
             HQ's own files and tokens, the vault database and other programs' environments stay walled off.",
            cfg.unsandboxed.lifetime_secs() / 3600,
        ),
        Lift::Full => (
            "This starts a coding helper with NO SANDBOX AT ALL. This is the wider of the two levels.",
            "On top of everything the sandbox-off level reaches (any file your user can read or change, every saved login, any network host), \
             HQ's own tokens, everything under ~/.hq, the vault database with all your notes, HQ's config and the other programs' environments become readable by it, \
             and it can read the key that lets this computer's HQ talk to its servers. Nothing HQ puts around a helper is in place.",
            cfg.unsandboxed.full_lifetime_secs() / 3600,
        ),
    };
    Some(format!(
        "{head}\n\n\
         Helper: {}\nComputer: {}\nFolder: {} ({worktree})\nTask: {}\nCommand policy: {}\n\
         Why, in the chat's own words: \u{201c}{}\u{201d}\n\n\
         {reach} \
         The command policy still sends a prod deploy, a delete or spending to a person, but a policy only reads the commands the helper types. \
         Copying files into a worktree is not a wall: the helper can still write anywhere you can.\n\n\
         This approval is for this one start. The helper stops after {hours} hours, and if resumed it comes back sandboxed. A helper it starts is sandboxed as usual. You can stop it from the sessions list at any time.",
        shown("harness", "(not named)"),
        shown("host", "this computer"),
        shown("cwd", "HQ's own folder"),
        shown("task_id", "none"),
        shown("policy", "builder"),
        shown(REASON_ARG, "(none given)"),
    ))
}

/// The branch name a default worktree gets, so no two unsandboxed starts share one.
pub fn default_branch() -> String {
    let nanos = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0);
    format!("hq/helper-{:x}", nanos as u64 & 0xff_ffff_ffff)
}

/// What one spent approval hands to the launch it is for.
#[derive(Debug, Clone)]
pub struct Grant {
    pub level: Lift,
    /// The approved call's argument digest: the card's reference.
    pub approval: String,
    pub reason: String,
    /// The web chat that asked, when there is one.
    pub asked_by: Option<String>,
    pub lifetime_secs: i64,
    /// No card: the computer was in `trusted_hosts`. Taking it off the list ends the helper.
    pub on_trust: bool,
}

tokio::task_local! {
    static GRANT: Mutex<Option<Grant>>;
}

/// Runs `fut` with `grant` available to the one launch it makes.
pub async fn scoped<F: Future>(grant: Grant, fut: F) -> F::Output {
    GRANT.scope(Mutex::new(Some(grant)), fut).await
}

/// Takes the grant for a launch. It can be taken once: one approval, one helper.
pub fn take() -> Option<Grant> {
    GRANT
        .try_with(|g| g.lock().unwrap_or_else(|e| e.into_inner()).take())
        .ok()
        .flatten()
}

/// `fut` with the grant moved into it, for a launch handed to `tokio::spawn`. Read when called.
pub fn carry<F: Future>(fut: F) -> impl Future<Output = F::Output> {
    let grant = take();
    async move {
        match grant {
            Some(g) => scoped(g, fut).await,
            None => fut.await,
        }
    }
}

/// Where a helper started unsandboxed ran, for its audit record.
pub struct Where<'a> {
    pub harness: &'a str,
    pub host: &'a str,
    pub cwd: &'a str,
    pub task: Option<&'a str>,
}

/// An approval in force on a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Active {
    pub level: Lift,
    pub since: i64,
    pub expires_at: i64,
}

/// Records the approval on the session (which must exist), starting its clock.
pub fn record_approved(db: &Database, session: &str, grant: &Grant, at: &Where<'_>) -> Result<()> {
    let now = chrono::Utc::now().timestamp();
    let detail = json!({
        "level": word(grant.level),
        "approval": grant.approval,
        "reason": grant.reason,
        "asked_by": grant.asked_by,
        "harness": at.harness,
        "host": at.host,
        "cwd": at.cwd,
        "task": at.task,
        "on_trust": grant.on_trust,
        "expires_at": now + grant.lifetime_secs,
    });
    db.with_conn(|c| {
        registry::record_event(
            c,
            session,
            EVENT_APPROVED,
            registry::ACTOR_HQ,
            Some(&detail.to_string()),
        )
    })
}

fn read(c: &rusqlite::Connection, session: &str) -> Result<Option<(Active, Value)>> {
    let kinds = [EVENT_APPROVED, EVENT_TAKEN_BACK, EVENT_ENDED];
    let Some((event, at)) = registry::latest_event_of(c, session, &kinds)? else {
        return Ok(None);
    };
    if event.kind == EVENT_ENDED {
        return Ok(None);
    }
    let detail: Value = event
        .detail
        .as_deref()
        .and_then(|d| serde_json::from_str(d).ok())
        .unwrap_or(Value::Null);
    // A record without a readable end counts as ended: never an approval that lasts forever.
    let Some(expires_at) = detail["expires_at"].as_i64() else {
        return Ok(None);
    };
    // A record that names no level is the narrower one.
    let level = match detail["level"].as_str() {
        Some("none") => Lift::Full,
        _ => Lift::Wide,
    };
    Ok(Some((
        Active {
            level,
            since: at,
            expires_at,
        },
        detail,
    )))
}

/// The approval in force on `session` at `now`, if any.
pub fn in_force(db: &Database, session: &str, now: i64) -> Result<Option<Active>> {
    Ok(db
        .with_conn(|c| read(c, session))?
        .map(|(a, _)| a)
        .filter(|a| now < a.expires_at))
}

/// Whether the config still allows an approval of `level`.
fn allowed(cfg: &AgentHostConfig, level: Lift) -> bool {
    cfg.unsandboxed.enabled && (level == Lift::Wide || cfg.unsandboxed.full_enabled)
}

/// How far `session` may run outside its sandbox right now. Only reads: a helper that is still
/// running keeps its record until it has been stopped, or nothing would ever stop it.
pub fn standing(
    db: &Database,
    cfg: &AgentHostConfig,
    session: &str,
    now: i64,
) -> Result<Option<Lift>> {
    Ok(db
        .with_conn(|c| read(c, session))?
        .filter(|(a, detail)| {
            now < a.expires_at && allowed(cfg, a.level) && !trust_withdrawn(cfg, detail)
        })
        .map(|(a, _)| a.level))
}

/// Whether the approval rested on a trusted computer that is no longer trusted.
fn trust_withdrawn(cfg: &AgentHostConfig, detail: &Value) -> bool {
    detail["on_trust"] == json!(true)
        && !cfg
            .unsandboxed
            .trusts(detail["host"].as_str().unwrap_or_default())
}

/// Why the approval still on record for `session` no longer counts, if that is so.
fn over(cfg: &AgentHostConfig, active: &Active, detail: &Value, now: i64) -> Option<&'static str> {
    if detail["taken_back"] == json!(true) {
        Some(match detail["why"].as_str() {
            Some("disabled") => "disabled",
            _ => "revoked",
        })
    } else if !allowed(cfg, active.level) || trust_withdrawn(cfg, detail) {
        Some("disabled")
    } else if now >= active.expires_at {
        Some("expired")
    } else {
        None
    }
}

/// What a session list or detail shows while an approval is in force: `{level, since,
/// expires_at}` (`level` is `off` or `none`), or `None`.
pub fn badge(c: &rusqlite::Connection, session: &str, now: i64) -> Result<Option<Value>> {
    Ok(read(c, session)?
        .map(|(a, _)| a)
        .filter(|a| now < a.expires_at)
        .map(|a| json!({ "level": word(a.level), "since": a.since, "expires_at": a.expires_at })))
}

/// Ends the approval on `session` (`why`: `expired`, `revoked`, `exited`, `disabled`). True when
/// there was one to end; ending twice records once.
pub fn end(db: &Database, session: &str, why: &str) -> Result<bool> {
    db.with_conn(|c| {
        if read(c, session)?.is_none() {
            return Ok(false);
        }
        registry::record_event(
            c,
            session,
            EVENT_ENDED,
            registry::ACTOR_HQ,
            Some(&json!({ "why": why }).to_string()),
        )?;
        Ok(true)
    })
}

/// An approval whose time is up, or that the config no longer allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    pub session: String,
    pub level: Lift,
    /// `expired`, `disabled` or `revoked`.
    pub why: &'static str,
}

/// Sessions with an approval that has not been ended, whatever its time.
pub fn open_sessions(db: &Database) -> Result<Vec<String>> {
    db.with_conn(|c| registry::ids_with_open_pair(c, EVENT_APPROVED, EVENT_ENDED))
}

/// The approvals that must end now: past their time, or switched off in the config (`enabled`,
/// and `full_enabled` for the second level).
pub fn due(db: &Database, cfg: &AgentHostConfig, now: i64) -> Result<Vec<Due>> {
    let mut out = Vec::new();
    for session in open_sessions(db)? {
        let Some((active, detail)) = db.with_conn(|c| read(c, &session))? else {
            continue;
        };
        let Some(why) = over(cfg, &active, &detail, now) else {
            continue;
        };
        out.push(Due {
            session,
            level: active.level,
            why,
        });
    }
    Ok(out)
}

/// One approval taken back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    pub session: String,
    pub level: Lift,
    pub why: String,
    /// The session was still running, so it was stopped.
    pub stopped: bool,
}

/// Takes `session`'s approval back: a sandbox cannot be applied to a process already running, so
/// the session is stopped (it stays resumable, and a resume is sandboxed), then the end is
/// recorded. A stop that fails leaves the approval on record but no longer in force, so nothing is
/// started under it, the next sweep tries again and nothing runs unsandboxed without a record.
/// `None` when there was no approval to take back.
pub fn revoke(db: &Arc<Database>, session: &str, why: &str) -> Result<Option<Ended>> {
    let Some((active, _)) = db.with_conn(|c| read(c, session))? else {
        return Ok(None);
    };
    let running = db
        .with_conn(|c| registry::get(c, session))?
        .is_some_and(|row| row.status == registry::STATUS_RUNNING);
    if running && let Err(e) = super::control::stop(db, session) {
        take_back(db, session, &active, why)?;
        return Err(e);
    }
    end(db, session, why)?;
    Ok(Some(Ended {
        session: session.to_string(),
        level: active.level,
        why: why.to_string(),
        stopped: running,
    }))
}

/// Notes that `active` counts for nothing any more though its helper could not be stopped yet.
fn take_back(db: &Database, session: &str, active: &Active, why: &str) -> Result<()> {
    let now = chrono::Utc::now().timestamp();
    // One that ran out by itself needs no note, and the sweep would write one at every try.
    if active.expires_at <= now {
        return Ok(());
    }
    let detail = json!({
        "level": word(active.level), "expires_at": now, "taken_back": true, "why": why,
    });
    db.with_conn(|c| {
        registry::record_event(
            c,
            session,
            EVENT_TAKEN_BACK,
            registry::ACTOR_HQ,
            Some(&detail.to_string()),
        )
    })
}

/// Ends a helper that a restarted host is holding, when its approval is over: the host would bring
/// it back as it was, without its sandbox. True when it was ended. It stays resumable, sandboxed.
pub(super) fn end_held(
    db: &Arc<Database>,
    host: &crate::agent_host::Host,
    row: &registry::HarnessSessionRow,
    cfg: &AgentHostConfig,
    now: i64,
) -> Result<bool> {
    let Some((active, detail)) = db.with_conn(|c| read(c, &row.id))? else {
        return Ok(false);
    };
    let Some(why) = over(cfg, &active, &detail, now) else {
        return Ok(false);
    };
    super::control::stop_on(db, host, row, None, registry::STOP_OWNER)?;
    end(db, &row.id, why)?;
    let ended = Ended {
        session: row.id.clone(),
        level: active.level,
        why: why.to_string(),
        stopped: true,
    };
    tell_ended(db, &ended);
    Ok(true)
}

/// Tells the owner that a helper was stopped because its approval ended.
pub fn tell_ended(db: &Database, e: &Ended) {
    let why = match e.why.as_str() {
        "disabled" => "the setting that allows it was switched off",
        "revoked" => "you took the approval back",
        _ => "its time ran out",
    };
    let row = db
        .with_conn(|c| registry::get(c, &e.session))
        .ok()
        .flatten();
    let label = match &row {
        Some(r) if r.label.is_empty() => r.harness.clone(),
        Some(r) => format!("{} ({})", r.label, r.harness),
        None => e.session.clone(),
    };
    let item = ValueItem::new(
        "session-supervisor",
        ValueKind::Fyi,
        format!("Helper '{label}' was stopped: its sandbox-off approval ended"),
        format!(
            "Session {} was running with its sandbox off, and {why}, so HQ stopped it. It stays resumable and resumes with its sandbox on. Start it unsandboxed again only if you need to, which asks you again.",
            e.session
        ),
    )
    .with_dedup_key(format!("unsandboxed-ended:{}:{}", e.session, e.why))
    .with_link(format!("/helpers/{}", e.session));
    let _ = hq_db::value_items::emit(db, &item);
}

/// What [`revoke_all`] did: the approvals taken back, and `(session, reason)` for each that could
/// not be.
#[derive(Debug, Default)]
pub struct RevokedAll {
    pub ended: Vec<Ended>,
    pub failed: Vec<(String, String)>,
}

/// Every approval taken back (`hq sessions revoke-unsandboxed --all`), and the ones that could not
/// be, with the reason.
pub fn revoke_all(db: &Arc<Database>, why: &str) -> Result<RevokedAll> {
    let (mut ended, mut failed) = (Vec::new(), Vec::new());
    for session in open_sessions(db)? {
        match revoke(db, &session, why) {
            Ok(Some(e)) => ended.push(e),
            Ok(None) => {}
            Err(e) => failed.push((session, e.to_string())),
        }
    }
    Ok(RevokedAll { ended, failed })
}

/// The supervisor's sweep: ends what [`due`] names and returns what it ended, for the notice.
pub fn sweep(db: &Arc<Database>, cfg: &AgentHostConfig, now: i64) -> Vec<Ended> {
    let due = match due(db, cfg, now) {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(error = %e, "unsandboxed sweep: could not read the approvals");
            return Vec::new();
        }
    };
    due.into_iter()
        .filter_map(|d| match revoke(db, &d.session, d.why) {
            Ok(ended) => ended,
            Err(e) => {
                tracing::warn!(session = %d.session, error = %e, "unsandboxed sweep: could not stop the session, will retry");
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> AgentHostConfig {
        AgentHostConfig::default()
    }

    fn call() -> Value {
        json!({
            "harness": "claude-code", "cwd": "/work/app", "task_id": "FR-1",
            "sandbox": "off", "sandbox_reason": "az needs my saved login",
        })
    }

    fn session(db: &Database, id: &str) {
        db.with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id,
                    harness: "claude-code",
                    label: "w",
                    cwd: "/tmp",
                    mission_id: None,
                    placement: registry::Placement {
                        host: "local",
                        agent_name: id,
                        workspace_id: "w",
                        pane_id: "p",
                    },
                    purpose: None,
                },
            )
        })
        .unwrap();
    }

    fn grant() -> Grant {
        Grant {
            approval: "abc".into(),
            reason: "az".into(),
            asked_by: None,
            lifetime_secs: 3600,
            on_trust: false,
            level: Lift::Wide,
        }
    }

    fn at() -> Where<'static> {
        Where {
            harness: "claude-code",
            host: "local",
            cwd: "/work/app",
            task: Some("FR-1"),
        }
    }

    #[test]
    fn only_off_is_a_request_and_other_values_are_refused() {
        assert!(requested(&call()));
        assert!(!requested(&json!({"sandbox": "on"})));
        assert!(!requested(&json!({})));
        assert_eq!(refusal(&json!({"sandbox": "on"}), &cfg()), None);
        assert!(refusal(&json!({"sandbox": "full"}), &cfg()).is_some());
        assert!(refusal(&json!({"sandbox": true}), &cfg()).is_some());
        assert_eq!(refusal(&call(), &cfg()), None);
    }

    #[test]
    fn none_is_a_second_level_with_its_own_switch_and_a_louder_card() {
        let mut a = call();
        a["sandbox"] = json!("none");
        assert_eq!(level(&a), Some(Lift::Full));
        assert_eq!(level(&call()), Some(Lift::Wide));
        assert_eq!(refusal(&a, &cfg()), None);
        let mut no_full = cfg();
        no_full.unsandboxed.full_enabled = false;
        assert!(refusal(&a, &no_full).unwrap().contains("full_enabled"));
        assert_eq!(refusal(&call(), &no_full), None);
        let card = describe(&a).unwrap();
        for part in [
            "NO SANDBOX AT ALL",
            "~/.hq",
            "vault database",
            "all your notes",
            "1 hours",
        ] {
            assert!(card.contains(part), "{part}: {card}");
        }
        assert!(!describe(&call()).unwrap().contains("NO SANDBOX AT ALL"));
        assert!(describe(&call()).unwrap().contains("stay walled off"));
    }

    #[test]
    fn a_global_off_and_every_proxy_for_someone_else_are_refused_before_asking() {
        let mut off = cfg();
        off.unsandboxed.enabled = false;
        assert!(refusal(&call(), &off).unwrap().contains("turned off"));
        for key in [
            "from_session",
            "_hq_caller_session",
            "_hq_connector",
            "_hq_handoff_scope",
            "_hq_tasks_scope",
            "team",
        ] {
            let mut a = call();
            a[key] = json!("x");
            assert!(refusal(&a, &cfg()).is_some(), "{key}");
        }
    }

    #[test]
    fn a_connector_may_ask_only_for_a_computer_the_owner_trusts() {
        let mut trusting = cfg();
        trusting.unsandboxed.trusted_hosts = vec!["termux-box".into()];
        let mut a = call();
        a["sandbox"] = json!("none");
        a["host"] = json!("termux-box");
        a["_hq_connector"] = json!("Claude");
        assert!(trusted(&a, &trusting));
        assert_eq!(refusal(&a, &trusting), None);
        // Another computer, no computer named, or nothing trusted: still refused.
        for host in [json!("laptop"), json!("")] {
            let mut other = a.clone();
            other["host"] = host;
            assert!(refusal(&other, &trusting).is_some());
        }
        assert!(refusal(&a, &cfg()).is_some());
        // Trust never reaches a helper, a team or a narrowed key.
        for key in [
            "from_session",
            "_hq_caller_session",
            "_hq_handoff_scope",
            "_hq_tasks_scope",
            "team",
        ] {
            let mut proxy = a.clone();
            proxy[key] = json!("x");
            assert!(refusal(&proxy, &trusting).is_some(), "{key}");
        }
        trusting.unsandboxed.full_enabled = false;
        assert!(refusal(&a, &trusting).is_some());
    }

    #[test]
    fn a_start_on_trust_ends_when_the_computer_is_taken_off_the_list() {
        let db = Database::open_memory().unwrap();
        session(&db, "hs-t");
        let at = Where {
            harness: "claude-code",
            host: "termux-box",
            cwd: "/t",
            task: None,
        };
        let mut on_trust = grant();
        on_trust.level = Lift::Full;
        on_trust.on_trust = true;
        record_approved(&db, "hs-t", &on_trust, &at).unwrap();
        let now = chrono::Utc::now().timestamp();
        let mut trusting = cfg();
        trusting.unsandboxed.trusted_hosts = vec!["termux-box".into()];
        assert_eq!(
            standing(&db, &trusting, "hs-t", now).unwrap(),
            Some(Lift::Full)
        );
        assert_eq!(standing(&db, &cfg(), "hs-t", now).unwrap(), None);
    }

    #[test]
    fn it_needs_a_plain_reason_a_named_harness_and_a_command_policy() {
        for bad in [
            json!(""),
            json!("a\nb"),
            json!("x\u{202e}y"),
            json!("x".repeat(301)),
        ] {
            let mut a = call();
            a[REASON_ARG] = bad;
            assert!(refusal(&a, &cfg()).is_some());
        }
        let mut a = call();
        a.as_object_mut().unwrap().remove(REASON_ARG);
        assert!(refusal(&a, &cfg()).is_some());
        for h in [json!("auto"), json!("")] {
            let mut a = call();
            a["harness"] = h;
            assert!(refusal(&a, &cfg()).unwrap().contains("harness"));
        }
        let mut a = call();
        a["harness"] = json!("codex");
        assert_eq!(refusal(&a, &cfg()), None);
        a["policy"] = json!("None");
        assert!(refusal(&a, &cfg()).unwrap().contains("policy"));
        a["policy"] = json!("builder");
        assert_eq!(refusal(&a, &cfg()), None);
    }

    #[test]
    fn the_marker_must_match_these_exact_arguments() {
        let mut a = call();
        assert!(!authorised(&a));
        a[MARKER_ARG] = json!(hq_core::approval_key::args_digest(&a));
        assert!(authorised(&a));
        // The marker is not part of the digest; any other change breaks the match.
        a["cwd"] = json!("/work/other");
        assert!(!authorised(&a));
        let mut b = call();
        b[MARKER_ARG] = json!("not a digest");
        assert!(!authorised(&b));
    }

    #[test]
    fn the_card_names_what_runs_what_stays_walled_and_when_it_ends() {
        let text = describe(&call()).unwrap();
        for part in [
            "sandbox OFF",
            "claude-code",
            "/work/app",
            "FR-1",
            "builder",
            "az needs my saved login",
            "HQ's own files and tokens",
            "worktree of its own",
            "hours",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert_eq!(describe(&json!({"harness": "codex"})), None);
    }

    #[tokio::test]
    async fn one_approval_is_one_launch_and_it_follows_a_spawned_task_only_when_carried() {
        assert!(take().is_none());
        scoped(grant(), async {
            assert!(tokio::spawn(async { take() }).await.unwrap().is_none());
            let carried = tokio::spawn(carry(async { (take().is_some(), take().is_some()) }))
                .await
                .unwrap();
            assert_eq!(carried, (true, false));
            // Carrying moved it out of this task.
            assert!(take().is_none());
        })
        .await;
        scoped(grant(), async {
            assert!(take().is_some());
            assert!(take().is_none());
        })
        .await;
    }

    #[test]
    fn an_approval_is_in_force_until_it_expires_or_is_ended_and_ending_records_once() {
        let db = Database::open_memory().unwrap();
        session(&db, "hs-a");
        let now = chrono::Utc::now().timestamp();
        assert_eq!(in_force(&db, "hs-a", now).unwrap(), None);
        record_approved(&db, "hs-a", &grant(), &at()).unwrap();
        let active = in_force(&db, "hs-a", now).unwrap().unwrap();
        assert!(active.expires_at - now > 3500 && active.expires_at - now <= 3601);
        assert_eq!(in_force(&db, "hs-a", active.expires_at).unwrap(), None);
        assert!(end(&db, "hs-a", "revoked").unwrap());
        assert!(!end(&db, "hs-a", "revoked").unwrap());
        assert_eq!(in_force(&db, "hs-a", now).unwrap(), None);
        // A new approval after an end is a new one.
        record_approved(&db, "hs-a", &grant(), &at()).unwrap();
        assert!(in_force(&db, "hs-a", now).unwrap().is_some());
    }

    #[test]
    fn the_level_is_kept_with_the_approval_and_a_record_without_one_is_the_narrower() {
        let db = Database::open_memory().unwrap();
        session(&db, "hs-a");
        session(&db, "hs-b");
        let mut g = grant();
        g.level = Lift::Full;
        record_approved(&db, "hs-a", &g, &at()).unwrap();
        let now = chrono::Utc::now().timestamp();
        assert_eq!(
            in_force(&db, "hs-a", now).unwrap().unwrap().level,
            Lift::Full
        );
        db.with_conn(|c| {
            registry::record_event(
                c,
                "hs-b",
                EVENT_APPROVED,
                "hq",
                Some(&json!({"expires_at": now + 60}).to_string()),
            )
        })
        .unwrap();
        assert_eq!(
            in_force(&db, "hs-b", now).unwrap().unwrap().level,
            Lift::Wide
        );
    }

    #[test]
    fn it_is_never_inherited_by_another_session() {
        let db = Database::open_memory().unwrap();
        session(&db, "hs-a");
        session(&db, "hs-b");
        record_approved(&db, "hs-a", &grant(), &at()).unwrap();
        let now = chrono::Utc::now().timestamp();
        assert!(in_force(&db, "hs-a", now).unwrap().is_some());
        assert_eq!(in_force(&db, "hs-b", now).unwrap(), None);
    }

    #[test]
    fn the_audit_record_says_who_what_where_and_which_approval() {
        let db = Database::open_memory().unwrap();
        session(&db, "hs-a");
        let mut g = grant();
        g.asked_by = Some("thread-1".into());
        record_approved(&db, "hs-a", &g, &at()).unwrap();
        let events = db
            .with_conn(|c| registry::list_events(c, "hs-a", 10))
            .unwrap();
        let e = events.iter().find(|e| e.kind == EVENT_APPROVED).unwrap();
        let d: Value = serde_json::from_str(e.detail.as_deref().unwrap()).unwrap();
        assert_eq!(d["approval"], "abc");
        assert_eq!(d["asked_by"], "thread-1");
        assert_eq!(d["cwd"], "/work/app");
        assert_eq!(d["harness"], "claude-code");
        assert_eq!(d["task"], "FR-1");
        assert_eq!(d["reason"], "az");
    }
    fn stopped(db: &Database, id: &str) {
        db.with_conn(|c| registry::set_status(c, id, registry::STATUS_STOPPED))
            .unwrap();
    }

    #[test]
    fn the_sweep_names_what_ran_out_or_was_switched_off_and_leaves_the_rest() {
        let db = Database::open_memory().unwrap();
        for id in ["hs-live", "hs-late", "hs-full", "hs-done"] {
            session(&db, id);
        }
        let now = chrono::Utc::now().timestamp();
        let mut late = grant();
        late.lifetime_secs = -5;
        let mut full = grant();
        full.level = Lift::Full;
        record_approved(&db, "hs-live", &grant(), &at()).unwrap();
        record_approved(&db, "hs-late", &late, &at()).unwrap();
        record_approved(&db, "hs-full", &full, &at()).unwrap();
        record_approved(&db, "hs-done", &grant(), &at()).unwrap();
        end(&db, "hs-done", "revoked").unwrap();

        let mut cfg = AgentHostConfig::default();
        let names = |due: Vec<Due>| -> Vec<(String, &'static str)> {
            let mut v: Vec<_> = due.into_iter().map(|d| (d.session, d.why)).collect();
            v.sort();
            v
        };
        assert_eq!(
            names(due(&db, &cfg, now).unwrap()),
            [("hs-late".to_string(), "expired")]
        );
        cfg.unsandboxed.full_enabled = false;
        assert_eq!(
            names(due(&db, &cfg, now).unwrap()),
            [
                ("hs-full".to_string(), "disabled"),
                ("hs-late".to_string(), "expired"),
            ]
        );
        cfg.unsandboxed.enabled = false;
        assert_eq!(
            due(&db, &cfg, now).unwrap().len(),
            3,
            "an ended one is never named again"
        );
    }

    #[test]
    fn a_revoke_of_a_session_no_longer_running_ends_the_approval_once() {
        let db = Arc::new(Database::open_memory().unwrap());
        session(&db, "hs-a");
        record_approved(&db, "hs-a", &grant(), &at()).unwrap();
        stopped(&db, "hs-a");
        let ended = revoke(&db, "hs-a", "revoked").unwrap().unwrap();
        assert_eq!((ended.level, ended.stopped), (Lift::Wide, false));
        assert_eq!(revoke(&db, "hs-a", "revoked").unwrap(), None);
        assert_eq!(in_force(&db, "hs-a", 0).unwrap(), None);
        assert_eq!(open_sessions(&db).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn the_badge_shows_only_while_the_approval_is_in_force() {
        let db = Database::open_memory().unwrap();
        session(&db, "hs-a");
        let now = chrono::Utc::now().timestamp();
        let badge = |at| db.with_conn(|c| badge(c, "hs-a", at)).unwrap();
        assert_eq!(badge(now), None);
        record_approved(&db, "hs-a", &grant(), &at()).unwrap();
        let b = badge(now).unwrap();
        assert_eq!(b["level"], "off");
        assert!(b["expires_at"].as_i64().unwrap() > now);
        assert_eq!(badge(now + 4000), None, "past its time");
        end(&db, "hs-a", "revoked").unwrap();
        assert_eq!(badge(now), None);
    }

    #[test]
    fn revoke_all_ends_every_open_approval() {
        let db = Arc::new(Database::open_memory().unwrap());
        for id in ["hs-a", "hs-b"] {
            session(&db, id);
            record_approved(&db, id, &grant(), &at()).unwrap();
            stopped(&db, id);
        }
        let done = revoke_all(&db, "revoked").unwrap();
        assert_eq!((done.ended.len(), done.failed.len()), (2, 0));
        assert!(open_sessions(&db).unwrap().is_empty());
    }

    /// The session of `session()` sits on a computer no test can reach, like one that is asleep.
    #[test]
    fn an_approval_taken_back_from_a_computer_that_is_asleep_counts_for_nothing_and_is_tried_again()
    {
        let db = Arc::new(Database::open_memory().unwrap());
        session(&db, "hs-away");
        db.with_conn(|c| {
            c.execute("UPDATE harness_sessions SET host = 'no-such-computer'", [])
                .map_err(Into::into)
        })
        .unwrap();
        record_approved(&db, "hs-away", &grant(), &at()).unwrap();
        let now = chrono::Utc::now().timestamp();
        assert_eq!(
            standing(&db, &cfg(), "hs-away", now).unwrap(),
            Some(Lift::Wide)
        );

        assert!(revoke(&db, "hs-away", "revoked").is_err());
        // The end is stamped with the time of the take back, which can be a second after `now`.
        let now = chrono::Utc::now().timestamp();
        assert_eq!(in_force(&db, "hs-away", now).unwrap(), None);
        assert_eq!(standing(&db, &cfg(), "hs-away", now).unwrap(), None);
        for _ in 0..3 {
            let again = due(&db, &cfg(), now).unwrap();
            assert_eq!((again.len(), again[0].why), (1, "revoked"));
            assert!(sweep(&db, &cfg(), now).is_empty());
        }
        let noted = db
            .with_conn(|c| registry::list_events(c, "hs-away", 50))
            .unwrap();
        let noted = noted.iter().filter(|e| e.kind == EVENT_TAKEN_BACK).count();
        assert_eq!(noted, 1, "noted once, however often it is tried");

        stopped(&db, "hs-away");
        let ended = sweep(&db, &cfg(), now);
        assert_eq!((ended.len(), ended[0].why.as_str()), (1, "revoked"));
        assert!(open_sessions(&db).unwrap().is_empty());
    }
}
