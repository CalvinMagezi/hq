//! What stands between a connector grant and HQ's tools (`docs/plans/claude-connector.md`,
//! "Limiting the blast radius"): a per-grant rate limit, the owner's signed approval for
//! high-risk calls, the gateway marker that names the connection, and a log of every call.

use crate::WsState;
use crate::mcp_http::{CallCaller, call_tool, rpc_ok};
use axum::Json;
use hq_core::types::{ValueItem, ValueKind};
use hq_db::connector_requests::{self as requests, Run};
use hq_db::mcp_connector::{self as store, GrantAccess};
use hq_db::value_items;
use hq_mcp::reach::Reach;
use hq_tools::approval_note::{ARGS_LEAD, MAX_REASON_CHARS};
use hq_tools::own_approvals as own;
use serde_json::{Value, json};
use std::time::Duration;

mod batch;
mod by_id;
mod tasks;

pub(crate) use tasks::request as task_request;

/// Calls one grant may make in a minute.
pub(crate) const MAX_CALLS_PER_MINUTE: i64 = 120;
/// Calls one launched session may make in a minute. Higher than a connector's: an agent loops
/// over tools, but a runaway one still gets stopped.
pub(crate) const MAX_SESSION_CALLS_PER_MINUTE: i64 = 300;
/// Calls one agent key (`hqp_`) may make in a minute. The same as a connector's: an outside agent
/// is one conversation or one CLI, not a launched helper looping over tools.
pub(crate) const MAX_PRINCIPAL_CALLS_PER_MINUTE: i64 = 120;
/// Session and principal rows share the connector call log, kept apart by these id prefixes.
const SESSION_LOG_PREFIX: &str = "session:";
const PRINCIPAL_LOG_PREFIX: &str = "principal:";
const PASS_LOG_PREFIX: &str = "pass:";
const RATE_WINDOW_SECS: i64 = 60;
/// How long a call that needs approval waits before answering "pending". claude.ai's own
/// tool timeout is not published, so this stays well under a minute.
pub(crate) const APPROVAL_WAIT: Duration = if cfg!(test) {
    Duration::from_millis(300)
} else {
    Duration::from_secs(40)
};
const APPROVAL_POLL: Duration = if cfg!(test) {
    Duration::from_millis(50)
} else {
    Duration::from_secs(1)
};
/// The outcome of a call the owner said no to.
const DECLINED: &str = "declined";
/// Arguments longer than this are not shown in a chat message, so such a call is refused
/// rather than approved from a cut view.
pub(crate) const SOURCE: &str = "mcp-connector";
/// Approval requests one grant may have waiting at once, so a hijacked conversation cannot
/// flood the owner's chat.
pub(crate) const MAX_WAITING_APPROVALS: i64 = 5;
/// How long an approval request, and a decline, lasts.
const APPROVAL_TTL_HOURS: i64 = 24;
/// Only requests from the last few hours count toward the cap: a card left over a day by an owner
/// who was away is not a loop.
const WAITING_COUNT_HOURS: i64 = 3;
/// At the cap, a waiting card this old gives way to a new one.
pub(crate) const STALE_CARD_MINUTES: i64 = 10;
/// Gateway markers start with this; a caller's copy never counts toward the arguments' hash.
const MARKER_PREFIX: &str = hq_core::approval_key::RUNTIME_ARG_PREFIX;

/// Who a connector's call comes from, and what it can reach.
pub(crate) struct Connector<'a> {
    pub grant: &'a GrantAccess,
    pub actor: &'a str,
    /// The tools its scope lists; `None` for all.
    pub allowed: Option<&'a [&'a str]>,
    /// What the owner's levels open and close on top.
    pub reach: &'a Reach,
}

/// One `tools/call` from a connector grant.
pub(crate) async fn connector_call(
    state: &WsState,
    id: Value,
    body: &Value,
    from: Connector<'_>,
    takes_tasks: bool,
) -> Json<Value> {
    let Connector {
        grant,
        actor,
        allowed,
        reach,
    } = from;
    let mut call = Call::of(body);
    let now = super::now();
    if over_limit(&state.db, &grant.grant_id, MAX_CALLS_PER_MINUTE, now) {
        log(&state.db, &grant.grant_id, &call, "rate_limited");
        return tool_text(
            id,
            true,
            "Too many calls from this connection in the last minute; wait and try again.",
        );
    }
    // `approval_run` is the held call sent again: from here on it is judged as that call.
    let replayed = match by_id::replayed(state, grant, &call, body) {
        Ok(replayed) => replayed,
        Err(stop) => {
            log(&state.db, &grant.grant_id, &call, stop.outcome);
            return tool_text(id, stop.is_error, &stop.text);
        }
    };
    let body = replayed.as_ref().unwrap_or(body);
    if replayed.is_some() {
        call = Call::of(body);
    }
    let approved = match confirmation(state, grant, actor, &call, allowed, reach, takes_tasks).await
    {
        Err(Held::Stopped(stop)) => {
            if stop.outcome == DECLINED {
                hq_mcp::reach::note_declined(&state.db, actor, &call.tool, &call.args);
            }
            log(&state.db, &grant.grant_id, &call, stop.outcome);
            return tool_text(id, stop.is_error, &stop.text);
        }
        Err(Held::Task { key, stored }) => {
            return tasks::keep(state, id, body, grant, &call, &key, stored.as_deref());
        }
        Ok(approved) => approved,
    };
    let caller = CallCaller {
        connector: Some(&grant.label),
        actor: Some(actor),
        reach: Some(reach),
        ..CallCaller::default()
    };
    let attested = attested_body(state, &call, body);
    let reply = call_tool(
        state,
        id,
        attested.as_ref().unwrap_or(body),
        allowed,
        caller,
    )
    .await;
    let failed = reply.0.get("error").is_some() || reply.0["result"]["isError"] == true;
    log(
        &state.db,
        &grant.grant_id,
        &call,
        if failed { "error" } else { "ok" },
    );
    if let Some(key) = approved {
        record_run(&state.db, &key, &reply.0);
    }
    reply
}

/// Keeps how an approved call ended, for the connection to ask about.
fn record_run(db: &hq_db::Database, key: &str, reply: &Value) {
    let said = reply["error"]["message"]
        .as_str()
        .or_else(|| reply["result"]["content"][0]["text"].as_str());
    let failed = reply.get("error").is_some() || reply["result"]["isError"] == true;
    let (run, detail) = if failed {
        (Run::Error, said)
    } else {
        (Run::Ok, None)
    };
    if let Err(e) = requests::record_run(db, key, run, detail) {
        tracing::warn!("connector: recording how an approved call ended failed: {e}");
    }
}

/// The body with the owner's attestation in the inner arguments, for a call that changes HQ
/// (`owner_attestation::attested_tools()`) and has just been approved on its card. Only this path
/// sets it: [`confirmation`] let the call through only after the owner approved this exact tool
/// and these exact arguments. `None` for every other call.
fn attested_body(state: &WsState, call: &Call, body: &Value) -> Option<Value> {
    let registry = &state.registry()?;
    let attested = hq_tools::owner_attestation::attested_tools().contains(&call.tool.as_str())
        || hq_mcp::reach::is_remote(registry, &call.tool);
    if !call.via_hq_call
        || !attested
        || !hq_mcp::gateway::needs_owner_confirmation(registry, &call.tool, &call.args)
    {
        return None;
    }
    let mut body = body.clone();
    let inner = body.pointer_mut("/params/arguments")?.as_object_mut()?;
    // A connected call sends the files the card named, byte for byte, or nothing.
    if hq_mcp::reach::is_remote(registry, &call.tool)
        && let Some(approved) = call.approved.get()
        && let Some(args) = inner.get_mut("args")
    {
        *args = hq_tools::connected_work::pinned(args, approved);
    }
    let args = inner.entry("args").or_insert_with(|| json!({}));
    if args.is_null() {
        *args = json!({});
    }
    args.as_object_mut()?.insert(
        hq_tools::owner_attestation::APPROVED_ARG.into(),
        json!(hq_tools::owner_attestation::attestation()),
    );
    Some(body)
}

/// One `tools/call` from a launched session that proved its token: logged by session id, tool
/// and argument digest (never the arguments), and limited per session.
pub(crate) async fn session_call(
    state: &WsState,
    id: Value,
    body: &Value,
    allowed: Option<&[&str]>,
    caller: CallCaller<'_>,
    session: &str,
) -> Json<Value> {
    let call = Call::of(body);
    let key = format!("{SESSION_LOG_PREFIX}{session}");
    if over_limit(&state.db, &key, MAX_SESSION_CALLS_PER_MINUTE, super::now()) {
        log(&state.db, &key, &call, "rate_limited");
        return tool_text(
            id,
            true,
            "Too many calls from this session in the last minute; wait and try again.",
        );
    }
    let reply = call_tool(state, id, body, allowed, caller).await;
    let failed = reply.0.get("error").is_some() || reply.0["result"]["isError"] == true;
    log(&state.db, &key, &call, if failed { "error" } else { "ok" });
    reply
}

/// One `tools/call` from an agent's own key: logged by principal id, tool and argument digest
/// (never the arguments), and limited per key so a looping agent cannot run up the phone's
/// database or flood the vault. The limit is on the key, not the owner's other keys, so a runaway
/// agent stops alone.
pub(crate) async fn principal_call(
    state: &WsState,
    id: Value,
    body: &Value,
    allowed: Option<&[&str]>,
    caller: CallCaller<'_>,
    principal: &str,
) -> Json<Value> {
    let call = Call::of(body);
    let key = format!("{PRINCIPAL_LOG_PREFIX}{principal}");
    if over_limit(
        &state.db,
        &key,
        MAX_PRINCIPAL_CALLS_PER_MINUTE,
        super::now(),
    ) {
        log(&state.db, &key, &call, "rate_limited");
        return tool_text(
            id,
            true,
            "Too many calls from this agent key in the last minute; wait and try again.",
        );
    }
    let reply = call_tool(state, id, body, allowed, caller).await;
    let failed = reply.0.get("error").is_some() || reply.0["result"]["isError"] == true;
    log(&state.db, &key, &call, if failed { "error" } else { "ok" });
    reply
}

/// Counts one ask for a pass from the Lockbox and says whether it is within `max` a minute.
pub(crate) fn pass_allowed(db: &hq_db::Database, actor: &str, max: i64) -> bool {
    let key = format!("{PASS_LOG_PREFIX}{actor}");
    let call = Call {
        tool: hq_tools::google::lend::METHOD.into(),
        args: Value::Null,
        digest: String::new(),
        via_hq_call: false,
        through_read: false,
        approved: Default::default(),
        why: None,
    };
    let ok = !over_limit(db, &key, max, super::now());
    log(db, &key, &call, if ok { "ok" } else { "rate_limited" });
    ok
}

/// An unreadable count fails closed, like the limit itself.
fn over_limit(db: &hq_db::Database, key: &str, max: i64, now: i64) -> bool {
    let busy = db.with_conn(|c| store::calls_since(c, key, now - RATE_WINDOW_SECS));
    busy.is_err() || busy.is_ok_and(|n| n >= max)
}

/// The tool a `tools/call` runs and the arguments it runs with: for `hq_call`, `hq_read` and
/// `hq_write`, the inner tool.
struct Call {
    tool: String,
    args: Value,
    digest: String,
    /// Only the three gateway call tools run a registry tool; any other name is `hq_discover` or
    /// refused. The owner's approval rules apply to a tool whichever of the three names it came by.
    via_hq_call: bool,
    /// It came in as `hq_read`, which the gateway refuses for any tool that is not read-only.
    through_read: bool,
    /// The stored text of the approval this call spent, when it had any.
    approved: std::sync::OnceLock<String>,
    /// Why the caller says it is asking, beside the arguments and never part of them: it does
    /// not reach the tool or the approval's digest.
    why: Option<String>,
}

impl Call {
    fn of(body: &Value) -> Self {
        let params = &body["params"];
        let outer = params["name"].as_str().unwrap_or_default();
        // `hq_show` is a call of one tool under its own name, and is judged as that call.
        let shown = (outer == hq_mcp::show::SHOW_TOOL)
            .then(|| Value::Object(hq_mcp::show::call_args(params["arguments"].as_object())));
        let via_hq_call = shown.is_some() || hq_mcp::gateway::runs_a_tool(outer);
        let (tool, args) = if via_hq_call {
            let inner = shown.as_ref().unwrap_or(&params["arguments"]);
            let args = match &inner["args"] {
                Value::Null => json!({}),
                a => a.clone(),
            };
            // Judged by the name the gateway will run, so an old name asks what the new one asks.
            let tool = inner["tool"].as_str().unwrap_or_default();
            let mut args = args;
            if let Some(alias) = hq_tool_api::aliases::alias_for(tool) {
                hq_tool_api::aliases::apply_preset(alias, &mut args);
            }
            let tool = hq_tool_api::aliases::canonical(tool).to_string();
            (tool, args)
        } else {
            (outer.to_string(), params["arguments"].clone())
        };
        let args = without_markers(&args);
        let digest = hq_core::approval_key::args_digest(&args);
        Self {
            tool,
            args,
            digest,
            via_hq_call,
            through_read: outer == hq_mcp::gateway::READ_TOOL,
            approved: Default::default(),
            why: params["arguments"]["why"]
                .as_str()
                .filter(|_| via_hq_call)
                .map(str::to_string),
        }
    }
}

fn without_markers(args: &Value) -> Value {
    match args {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| !k.starts_with(MARKER_PREFIX))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Why a call did not run.
struct Stop {
    outcome: &'static str,
    is_error: bool,
    text: String,
}

/// What a call that may not run now gets.
enum Held {
    Stopped(Stop),
    /// The client takes tasks and the call waits on the owner: it is kept as one.
    Task {
        key: String,
        stored: Option<String>,
    },
}

impl From<Stop> for Held {
    fn from(stop: Stop) -> Self {
        Self::Stopped(stop)
    }
}

/// What the key of every approval of one connection's calls to `tool` begins with.
pub(crate) fn approval_prefix(grant_id: &str, tool: &str) -> String {
    format!("{}{tool}:", requests::key_prefix(grant_id))
}

/// `Ok` when the call may run now, with the approval's key when one was spent on it; otherwise
/// what it gets instead. An approval is bound to this grant, this tool and these exact
/// arguments, and is spent by the one call it lets through.
async fn confirmation(
    state: &WsState,
    grant: &GrantAccess,
    actor: &str,
    call: &Call,
    allowed: Option<&[&str]>,
    reach: &Reach,
    takes_tasks: bool,
) -> Result<Option<String>, Held> {
    let Some(registry) = &state.registry() else {
        return Ok(None);
    };
    // A tool outside the grant's scope is refused by the gateway; the owner is never asked.
    // `hq_read` of a tool that can change things is refused by the gateway, so the owner is not
    // asked about a call that cannot run.
    let refused_unread = call.through_read
        && !hq_tool_api::traits::has(&call.tool, hq_tool_api::traits::Trait::ReadOnly)
        && !hq_mcp::reach::only_looks(registry, &call.tool, &call.args);
    let marked = |tool: &str, args: &Value| reach.marked(allowed, actor, tool, args);
    let gated = call.via_hq_call
        && !refused_unread
        && reach.has(allowed, &call.tool)
        && hq_mcp::gateway::needs_owner_confirmation(registry, &call.tool, &call.args);
    if !gated {
        return Ok(None);
    }
    if let Some(stop) = batch::refusal(state, registry, call, actor, allowed, reach) {
        return Err(stop.into());
    }
    // The owner said ahead of time how far this app goes with that tool, so they are not asked again.
    if let Some(text) = hq_mcp::reach::too_far(&state.db, actor, &call.tool, &call.args) {
        return Err(Stop {
            outcome: "refused",
            is_error: true,
            text,
        }
        .into());
    }
    // Before any file the call names is read: may this caller send it at all.
    if hq_mcp::reach::is_remote(registry, &call.tool)
        && let Some(why) = hq_mcp::reach::may_not_attach(
            Some(reach),
            allowed,
            Some(actor),
            Some(&grant.label),
            &call.args,
        )
    {
        return Err(Stop {
            outcome: "refused",
            is_error: true,
            text: format!("{why} Nothing ran and the owner was not asked."),
        }
        .into());
    }
    // A handoff of a stored task types the task's text: the approval shows it and is bound to it.
    let Some(stored) = stored_text(state, call) else {
        return Err(lookup_failed().into());
    };
    let prefix = requests::key_prefix(&grant.grant_id);
    let digest = hq_tools::approval_note::bound_digest(&call.digest, stored.as_deref());
    let key = format!("{prefix}{}:{digest}", call.tool);
    // Before the approval is looked up, since looking uses it up: a call that could not run now
    // (its computer is off, a program is missing) raises no card and leaves a yes unused.
    if let Some(stop) = cannot_run_now(registry, call, &marked).await {
        return Err(stop.into());
    }
    match gate(&state.db, &key) {
        None => return Err(lookup_failed().into()),
        Some(Gate::Run) => return spent(state, call, key, stored.as_deref()),
        Some(Gate::Declined) => return Err(declined(&state.db, &grant.grant_id, &key).into()),
        Some(Gate::Ask) => {
            if let Some(stop) = cannot_run(registry, grant, call, &marked).await {
                return Err(stop.into());
            }
            if let Err(stop) = ask_owner(state, grant, call, &key, &prefix, stored.as_deref()) {
                return Err(stop.into());
            }
        }
        Some(Gate::Wait) => {}
    }
    if takes_tasks {
        return Err(Held::Task { key, stored });
    }
    match wait_for_owner(state, grant, &call.tool, &key).await {
        None => spent(state, call, key, stored.as_deref()),
        Some(stop) => Err(stop.into()),
    }
}

/// An approval just spent on `call`: it runs unless what it works on changed since the owner saw
/// it.
fn spent(
    state: &WsState,
    call: &Call,
    key: String,
    stored: Option<&str>,
) -> Result<Option<String>, Held> {
    let Some(stop) = unchanged(state, call, stored) else {
        return Ok(Some(key));
    };
    if let Err(e) = requests::record_run(&state.db, &key, Run::Refused, Some(&stop.text)) {
        tracing::warn!("connector: recording a refused call failed: {e}");
    }
    Err(stop.into())
}

/// The arguments of a call to a tool, with what HQ proved about the caller ([`Reach::marked`]).
type Marked<'a> = &'a (dyn Fn(&str, &Value) -> Value + Sync);

/// The tool's own check of the call, made before a card: the owner is not asked to approve a call
/// the tool would then refuse.
async fn cannot_run(
    registry: &hq_tool_api::registry::ToolRegistry,
    grant: &GrantAccess,
    call: &Call,
    marked: Marked<'_>,
) -> Option<Stop> {
    use hq_core::types::ValidationResult;
    let mut args = marked(&call.tool, &call.args);
    if let Some(args) = args.as_object_mut() {
        args.insert("_hq_connector".into(), json!(grant.label));
    }
    let tool = registry.get(&call.tool)?;
    match hq_tool_api::registry::check_before_asking(tool, &args).await {
        ValidationResult::Err { message, .. } => Some(Stop {
            outcome: "refused",
            is_error: true,
            text: format!("{message} Nothing ran and the owner was not asked."),
        }),
        _ => None,
    }
}

/// Why the call, or a step of it, could not run on this device or its computer right now.
async fn cannot_run_now(
    registry: &hq_tool_api::registry::ToolRegistry,
    call: &Call,
    marked: Marked<'_>,
) -> Option<Stop> {
    let why = why_not_now(registry, call, marked).await?;
    Some(Stop {
        outcome: "refused",
        is_error: true,
        text: format!("{why} {}", hq_tool_api::registry::NOT_ASKED),
    })
}

async fn why_not_now(
    registry: &hq_tool_api::registry::ToolRegistry,
    call: &Call,
    marked: Marked<'_>,
) -> Option<String> {
    match hq_tools::run_steps::parse(&call.args) {
        Ok(steps) if call.tool == hq_tools::run_steps::TOOL => {
            let mut found = None;
            for (i, step) in steps.iter().enumerate() {
                if let Some(tool) = registry.get(&step.tool)
                    && let Some(why) = tool.cannot_run_now(&marked(&step.tool, &step.args)).await
                {
                    found = Some(format!("step {}: {why}", i + 1));
                    break;
                }
            }
            found
        }
        _ => {
            let args = marked(&call.tool, &call.args);
            registry.get(&call.tool)?.cannot_run_now(&args).await
        }
    }
}

/// What the call acts on beyond its arguments, as stored now. `None` when it cannot be read.
fn stored_text(state: &WsState, call: &Call) -> Option<Option<String>> {
    hq_tools::approval_note::stored_text(&state.db, &call.tool, &call.args).ok()
}

/// An approval covers the stored text the owner saw; a call whose text changed does not run.
fn unchanged(state: &WsState, call: &Call, approved: Option<&str>) -> Option<Stop> {
    match stored_text(state, call) {
        Some(now) if now.as_deref() == approved => {
            if let Some(text) = now {
                // What the owner saw goes with the call, so it can be held to it.
                let _ = call.approved.set(text);
            }
            None
        }
        Some(now) => Some(Stop {
            outcome: "refused",
            is_error: true,
            text: format!(
                "What this {} call works on changed after the owner approved it, so nothing \
                 ran. Call again to ask the owner about it as it is now.{}",
                call.tool,
                now.map(|n| format!("\n\n{n}")).unwrap_or_default()
            ),
        }),
        None => Some(lookup_failed()),
    }
}

/// Where the approval for one exact call stands, spending it when it is there to spend.
/// `None` when the store cannot be read.
fn gate(db: &hq_db::Database, key: &str) -> Option<Gate> {
    Some(match value_items::approval_gate(db, key).ok()? {
        value_items::ApprovalGate::Run => Gate::Run,
        value_items::ApprovalGate::Pending(state) => Gate::from_state(state),
    })
}

async fn wait_for_owner(
    state: &WsState,
    grant: &GrantAccess,
    tool: &str,
    key: &str,
) -> Option<Stop> {
    let db = &state.db;
    let deadline = tokio::time::Instant::now() + APPROVAL_WAIT;
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(APPROVAL_POLL).await;
        match gate(db, key) {
            Some(Gate::Run) => return None,
            Some(Gate::Declined) => return Some(declined(db, &grant.grant_id, key)),
            None => return Some(lookup_failed()),
            _ => {}
        }
    }
    Some(Stop {
        outcome: "pending",
        is_error: false,
        text: pending_text(db, &grant.grant_id, tool, key),
    })
}

/// What a call that still waits is told: that it has not run, where the owner sees it, when it
/// lapses, and how to check, run or take back the request without sending it all again.
fn pending_text(db: &hq_db::Database, grant_id: &str, tool: &str, key: &str) -> String {
    let together = batch::hint(tool);
    let mut text = format!(
        "Waiting for the owner to approve this {tool} call in HQ (sent to their chat and the web \
         inbox). It has not run, so do not say it was done."
    );
    let Ok(Some(request)) = requests::latest_by_key(db, grant_id, key) else {
        return format!(
            "{text} Once they say it is approved, call hq_call again with exactly the same tool \
             and arguments; any change needs a new approval.{together}"
        );
    };
    let id = &request.id;
    text.push_str(&format!(" Request id {id}."));
    if let Some(at) = request.lapses_at {
        text.push_str(&format!(" It lapses {} if nobody answers.", own::stamp(at)));
    }
    if let Some(away) = own::away_line(db) {
        text.push(' ');
        text.push_str(&away);
    }
    text.push_str(&format!(
        " To wait for their answer without asking again: hq_read {status} args \
         {{\"id\": \"{id}\", \"wait_seconds\": 90}}. Once approved, run it \
         with hq_write {run} args {{\"id\": \"{id}\"}} (sending exactly the same tool and arguments \
         again also works; any change needs a new approval). If you no longer need it: \
         {withdraw}.{together}",
        status = own::STATUS_TOOL,
        run = own::RUN_TOOL,
        withdraw = own::WITHDRAW_TOOL,
    ));
    text
}

/// Where an approval for one exact call stands.
#[derive(Debug, PartialEq)]
enum Gate {
    Run,
    /// No live request: send one.
    Ask,
    Wait,
    Declined,
}

impl Gate {
    #[cfg(test)]
    fn from_latest(
        latest: Option<value_items::LatestEngagement>,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Self {
        Self::from_state(value_items::RequestState::from_latest(latest, now))
    }

    fn from_state(state: value_items::RequestState) -> Self {
        match state {
            value_items::RequestState::Ask => Self::Ask,
            value_items::RequestState::Wait => Self::Wait,
            value_items::RequestState::Declined => Self::Declined,
        }
    }
}

fn lookup_failed() -> Stop {
    Stop {
        outcome: "error",
        is_error: true,
        text: "HQ could not check the owner's approvals just now; nothing ran. Try again shortly."
            .into(),
    }
}

fn declined(db: &hq_db::Database, grant_id: &str, key: &str) -> Stop {
    let mut text = String::from(
        "The owner declined this exact call. Do not retry it with the same arguments; \
         ask them what they want instead.",
    );
    if let Ok(Some(request)) = requests::latest_by_key(db, grant_id, key)
        && let Some(note) = request.owner_note
    {
        text.push_str(&format!(" They wrote: \"{note}\""));
    }
    Stop {
        outcome: DECLINED,
        is_error: true,
        text,
    }
}

/// Files the approval request and sends it to the owner's chat at once, past the batching.
fn ask_owner(
    state: &WsState,
    grant: &GrantAccess,
    call: &Call,
    key: &str,
    prefix: &str,
    stored: Option<&str>,
) -> Result<(), Stop> {
    // Like the chat's own cards (`owner_approval`): only the last few hours count, and at the cap
    // a card left waiting over ten minutes gives way to the new one. A tight loop still stops.
    let since = chrono::Utc::now() - chrono::Duration::hours(WAITING_COUNT_HOURS);
    let waiting = value_items::count_waiting_since_with_prefix(&state.db, prefix, since)
        .map_err(|_| lookup_failed())?;
    // Cards taken back a moment ago count too, so filing and withdrawing cannot buzz the owner
    // without end.
    let stale = chrono::Utc::now() - chrono::Duration::minutes(STALE_CARD_MINUTES);
    let taken_back = requests::withdrawn_since(&state.db, &grant.grant_id, stale)
        .map_err(|_| lookup_failed())?;
    let full = waiting + taken_back >= MAX_WAITING_APPROVALS;
    let replaced = full
        && value_items::retire_oldest_waiting_since_with_prefix(&state.db, prefix, since, stale)
            .map_err(|_| lookup_failed())?;
    if full && !replaced {
        return Err(Stop {
            outcome: "refused",
            is_error: true,
            text: format!(
                "{MAX_WAITING_APPROVALS} approval requests from this connection are already waiting \
                 for the owner, or were just taken back. Wait for them to answer before asking \
                 for more; {status} lists them.",
                status = own::STATUS_TOOL
            ),
        });
    }
    let shown = serde_json::to_string_pretty(&call.args).unwrap_or_default();
    let stored_chars = stored.map_or(0, |s| s.chars().count());
    if shown.chars().count() + stored_chars
        > hq_tools::request_view::card_limit(&call.tool, &call.args)
    {
        return Err(Stop {
            outcome: "refused",
            is_error: true,
            text: format!(
                "This {} call is too large for the owner to review in a message, so it cannot be \
                 approved from here. Ask the owner to do it themselves, or send a smaller call.",
                call.tool
            ),
        });
    }
    let note = hq_tools::approval_note::for_call(&call.tool, &call.args)
        .into_iter()
        .chain(stored.map(|s| hq_tools::approval_note::stored_note_for(&call.tool, s)))
        .map(|n| format!("{n}\n\n"))
        .collect::<String>();
    let why = call
        .why
        .as_deref()
        .and_then(|why| hq_tools::approval_note::reason_line(&grant.label, why));
    let why_shown = why.map(|line| format!("{line}\n\n")).unwrap_or_default();
    let mut item = ValueItem::new(
        SOURCE,
        ValueKind::ActionNeeded,
        batch::title(&grant.label, call),
        hq_core::text::show_hidden(&format!(
            "The connection \"{}\" asks to run {} {ARGS_LEAD}{shown}\n\n\
             {note}{why_shown}{} If you did not ask for this, \
             dismiss it and disconnect the connection in Settings.",
            grant.label,
            call.tool,
            hq_tools::approval_note::closing(&call.tool)
        )),
    )
    .with_dedup_key(key.to_string())
    .owner_only(true);
    item.expires_at = Some(chrono::Utc::now() + chrono::Duration::hours(APPROVAL_TTL_HOURS));
    let filed = hq_db::approval_requests::file(&state.db, &item).map_err(|_| lookup_failed())?;
    if filed == hq_db::approval_requests::Filed::New {
        let held = requests::HeldCall {
            from: grant.label.clone(),
            tool: call.tool.clone(),
            args: call.args.clone(),
            stored: stored.map(str::to_string),
            why: call
                .why
                .as_deref()
                .map(|w| hq_db::card_withdraw::plain_line(w, MAX_REASON_CHARS))
                .filter(|w| !w.is_empty()),
        };
        // Without it the card still works; only running it by id does not.
        if let Err(e) = requests::hold_call(&state.db, &item.id, &held) {
            tracing::warn!("connector: keeping the call behind a card failed: {e}");
        }
    }
    Ok(())
}

/// Longest tool name the log keeps: real names are far shorter, and a caller picks this one.
const MAX_LOGGED_TOOL_CHARS: usize = 64;

fn log(db: &hq_db::Database, log_id: &str, call: &Call, outcome: &str) {
    let tool: String = if call.tool.is_empty() {
        "unknown".into()
    } else {
        call.tool.chars().take(MAX_LOGGED_TOOL_CHARS).collect()
    };
    let logged =
        db.with_conn(|c| store::record_call(c, log_id, &tool, outcome, &call.digest, super::now()));
    if let Err(e) = logged {
        tracing::warn!("connector: logging a call failed: {e}");
    }
}

fn tool_text(id: Value, is_error: bool, text: &str) -> Json<Value> {
    rpc_ok(
        id,
        json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }),
    )
}

#[cfg(test)]
mod tests;
