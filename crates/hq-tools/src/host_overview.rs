//! `host_overview`: every configured host, its agents and its lane allowances in one reply.
//!
//! Each host is checked on its own thread, so a laptop that is asleep cannot hold up the VPS.
//! A host reports back in stages (version, agents, quota) and the collector keeps whatever
//! arrived before the deadline: a late quota read does not erase a version that answered. A host
//! that says nothing in time is `unknown`, never `reachable`. Nothing here reads the filesystem
//! or a credential, and reachability is never taken from config.

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use hq_core::config::HqConfig;
use hq_core::quota::{Confidence, QuotaSource};
use hq_db::Database;
use serde::Serialize;
use serde_json::{Value, json};

use crate::agent_host::tools::{agent_rows, managed_names};
use crate::agent_host::{AgentHostError, AgentInfo, Host, all_hosts, blocking};
use crate::harness_session as harness;
use crate::lane_quotas::{self, LaneView, Options};
use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;
use std::sync::Arc;

/// Longest one host gets for all three checks. Native calls are bounded at 15s (quota 25s), so
/// this lets one slow step finish without letting a dead host stall the answer.
pub const HOST_TIMEOUT: Duration = Duration::from_secs(30);
/// Ceiling for the whole call, whatever the per-host bound is.
pub const OVERALL_BOUND: Duration = Duration::from_secs(45);

const TIMED_OUT: &str = "no answer from the host within the time limit";
const MISSING_STAGE: &str = "the host did not finish this check in time";

#[derive(Debug, Clone, Copy)]
pub struct Bounds {
    pub per_host: Duration,
    pub overall: Duration,
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            per_host: HOST_TIMEOUT,
            overall: OVERALL_BOUND,
        }
    }
}

impl Bounds {
    /// The per-host limit can never stretch the call past the overall bound.
    fn effective(&self) -> Duration {
        self.per_host.min(self.overall)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reachability {
    Reachable,
    Unreachable,
    Unknown,
    /// The phone HQ runs on: it has no terminal host to reach.
    ThisDevice,
}

/// Why a reading is, or is not, a balance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaStatus {
    Available,
    NotExposed,
    CheckFailed,
    Stale,
}

/// What one host reported, stage by stage, as it finished.
enum Stage {
    Version(Result<String, AgentHostError>, DateTime<Utc>),
    Agents(Result<Vec<Value>, AgentHostError>),
    Harnesses(Vec<Value>),
    Desk(Result<Value, AgentHostError>),
    Quota(QuotaOutcome),
}

struct QuotaOutcome {
    /// The host answered the quota question; `Some` when it did not and stored readings stand in.
    host_error: Option<String>,
    lanes: Vec<LaneView>,
    enabled: bool,
    /// The reading could not be taken at all (unknown lane name, store failure).
    failed: Option<String>,
}

/// What one overview call needs besides the hosts.
pub struct Inputs {
    pub db: std::sync::Arc<Database>,
    pub cfg: HqConfig,
    pub refresh: bool,
    pub bounds: Bounds,
}

/// Checks every host in parallel and returns one row each, in host order. Blocks up to the
/// overall bound: call it from a blocking thread.
pub fn overview(hosts: Vec<Host>, inputs: &Inputs) -> Value {
    overview_on(hosts, inputs, crate::machines::on_phone_hub())
}

/// [`overview`] with the answer to "is this a phone hub" given, so a test can say yes on a computer.
pub(crate) fn overview_on(hosts: Vec<Host>, inputs: &Inputs, phone_hub: bool) -> Value {
    let started = Instant::now();
    if inputs.refresh {
        // Asking now also asks each machine for its typed facts (disk, power, heat), side by side.
        crate::machines::refresh_on(&inputs.db, hosts.clone(), phone_hub);
    }
    let managed = managed_names(&inputs.db).unwrap_or_default();
    let pending: Vec<_> = hosts
        .into_iter()
        .map(|h| {
            let name = h.name().to_string();
            if crate::machines::is_phone_hub_native(&name, phone_hub) {
                // No terminal host runs on a phone, so there is nothing to ask.
                return (name, None);
            }
            let (tx, rx) = mpsc::channel();
            let worker = Worker {
                host: h,
                tx,
                db: inputs.db.clone(),
                cfg: inputs.cfg.clone(),
                refresh: inputs.refresh,
                managed: managed.clone(),
            };
            // Detached on purpose: a thread stuck on a dead ssh must not hold the reply, and it
            // ends by itself when the transport's own deadline fires.
            std::thread::spawn(move || worker.run());
            (name, Some(rx))
        })
        .collect();
    let deadline = started + inputs.bounds.effective();
    let max_age = chrono::Duration::minutes(inputs.cfg.quota.interval_minutes.max(1) as i64);
    let rows: Vec<Value> = pending
        .into_iter()
        .map(|(name, rx)| match rx {
            Some(rx) => collect(&name, rx, deadline, max_age),
            None => this_device_row(&name),
        })
        .collect();
    let now = Utc::now().timestamp();
    let mut out = json!({
        "generated_at": Utc::now(),
        "mode": if inputs.refresh { "refresh" } else { "cached" },
        // The registry: what each machine is for and what it last said about itself, with how old
        // that is. A machine that did not answer its last look is marked offline and stale, with
        // one reason from a closed list and, where a host is too old, how to update it.
        "machines": machine_views(&inputs.db, &rows, now, phone_hub),
        "hosts": rows,
    });
    // Whether every computer answers and is current, as the last check found it.
    if let Some(kept) = crate::kept::computers::view(&inputs.db, now) {
        out["kept"] = kept;
    }
    // What is wrong with HQ itself since its updates, and whether a disk is about to fill.
    if let Some(running) = crate::kept::running::view(&inputs.db, now) {
        out["all_running"] = running;
    }
    if let Some(runs_well) = crate::kept::release::view(&inputs.db, now) {
        out["runs_well"] = runs_well;
    }
    if let Some(room) = crate::kept::room::view(&inputs.db, now) {
        out["room"] = room;
    }
    // What night testing is set to and how its newest night went, once it has been used.
    if let Ok(night) = crate::night_tests::overview(&inputs.db, &inputs.cfg.night_tests)
        && (night["on"] == true || !night["last_night"].is_null())
    {
        out["night_tests"] = night;
    }
    out
}

/// The host row for the phone HQ itself runs on: it has no terminal host, which is a fact about
/// the phone and not a failure.
fn this_device_row(name: &str) -> Value {
    json!({
        "host": name,
        "reachability": Reachability::ThisDevice,
        "checked_at": Utc::now(),
        "version": Value::Null,
        "reason": "This is the phone HQ runs on. It has no built-in terminal host, so there are no agents or desk here. Its own state is under machines.",
        "reason_kind": Value::Null,
        "agents": Value::Null,
        "agents_error": Value::Null,
        "harnesses": Value::Null,
        "desk": Value::Null,
        "quota": { "enabled": false, "rows": [] },
    })
}

/// The registry's machines, each told why its last look failed (from the host row of the same
/// name) and, for a host too old to report facts, which build it runs.
fn machine_views(db: &Database, rows: &[Value], now: i64, phone_hub: bool) -> Vec<Value> {
    let machines = crate::machines::listed(db, phone_hub);
    machines
        .iter()
        .map(|m| {
            let row = rows
                .iter()
                .find(|r| r["host"].as_str() == Some(m.id.as_str()));
            let reason = row.and_then(|r| r["reason_kind"].as_str());
            let mut v = crate::machines::view(m, now);
            let (state, why, next_step) = crate::machines::status(m, now, reason);
            if let Some(r) = reason {
                v["offline_reason"] = json!(r);
            }
            if state == crate::machines::Status::Unsupported
                && let Some(version) = row.and_then(|r| r["version"].as_str())
            {
                v["why"] = json!(format!("{why} It runs {version}."));
            } else {
                v["why"] = json!(why);
            }
            v["next_step"] = json!(next_step);
            v
        })
        .collect()
}

/// An outside agent reads a machine's state only after the owner's card (`device_state`), so its
/// overview says which machines there are and whether they answer, and no more about them.
fn withhold_machine_state(overview: &mut Value) {
    const KEPT: &[&str] = &[
        "id",
        "name",
        "kind",
        "status",
        "reachable",
        "last_seen",
        "offline_reason",
    ];
    let Some(machines) = overview.get_mut("machines").and_then(Value::as_array_mut) else {
        return;
    };
    for m in machines {
        if let Some(fields) = m.as_object_mut() {
            fields.retain(|k, _| KEPT.contains(&k.as_str()));
        }
    }
    overview["machine_state"] =
        json!("Not in this answer. Ask device_state, which asks the owner once per machine.");
}

struct Worker {
    host: Host,
    tx: Sender<Stage>,
    db: std::sync::Arc<Database>,
    cfg: HqConfig,
    refresh: bool,
    managed: Vec<(String, String, String)>,
}

impl Worker {
    fn run(self) {
        let checked_at = Utc::now();
        let version = self.host.version();
        let up = version.is_ok();
        let _ = self.tx.send(Stage::Version(version, checked_at));
        if !up {
            // Stored quota readings are still worth showing, marked stale, for a host that is down.
            let _ = self.tx.send(Stage::Quota(self.quota()));
            return;
        }
        let name = self.host.name().to_string();
        let agents = self
            .host
            .agents()
            .map(|a: Vec<AgentInfo>| agent_rows(&name, &a, &self.managed));
        let _ = self.tx.send(Stage::Agents(agents));
        let _ = self.tx.send(Stage::Harnesses(harness_rows(&self.host)));
        let _ = self.tx.send(Stage::Desk(self.host.desk()));
        let _ = self.tx.send(Stage::Quota(self.quota()));
    }

    fn quota(&self) -> QuotaOutcome {
        let opts = Options {
            refresh: self.refresh,
            host: Some(self.host.name().to_string()),
            lane: None,
        };
        let hosts = std::slice::from_ref(&self.host);
        match lane_quotas::read_hosts(&self.db, &self.cfg, hosts, &opts, Utc::now()) {
            Ok(report) => QuotaOutcome {
                host_error: report.hosts.first().and_then(|h| h.error.clone()),
                lanes: report.lanes,
                enabled: report.enabled,
                failed: None,
            },
            Err(e) => QuotaOutcome {
                host_error: None,
                lanes: Vec::new(),
                enabled: true,
                failed: Some(e.to_string()),
            },
        }
    }
}

/// Which harnesses the host can start. Only a host that answers the question gets `true` or
/// `false`; a profile that runs through a shell or a full path cannot be looked for, so it stays
/// `unknown` rather than being called installed.
fn harness_rows(host: &Host) -> Vec<Value> {
    let known = harness::known_harnesses();
    let program = |name: &str| {
        harness::spec::resolve(name)
            .ok()
            .and_then(|r| harness::plain_binary(&r))
            .filter(|p| !p.starts_with('/'))
    };
    let mut programs: Vec<String> = known.iter().filter_map(|n| program(n)).collect();
    programs.sort();
    programs.dedup();
    let found = host.installed_programs(&programs);
    known
        .iter()
        .map(
            |name| json!({ "name": name, "installed": installed(found.as_deref(), program(name)) }),
        )
        .collect()
}

fn installed(found: Option<&[String]>, program: Option<String>) -> Value {
    match (found, program) {
        (Some(found), Some(p)) => json!(found.contains(&p)),
        _ => json!("unknown"),
    }
}

/// What has arrived for one host so far.
#[derive(Default)]
struct Gathered {
    version: Option<(Result<String, AgentHostError>, DateTime<Utc>)>,
    agents: Option<Result<Vec<Value>, AgentHostError>>,
    harnesses: Option<Vec<Value>>,
    desk: Option<Result<Value, AgentHostError>>,
    quota: Option<QuotaOutcome>,
}

impl Gathered {
    fn take(&mut self, stage: Stage) {
        match stage {
            Stage::Version(v, at) => self.version = Some((v, at)),
            Stage::Agents(a) => self.agents = Some(a),
            Stage::Harnesses(h) => self.harnesses = Some(h),
            Stage::Desk(d) => self.desk = Some(d),
            Stage::Quota(q) => self.quota = Some(q),
        }
    }

    /// Quota is the last stage a worker sends, so having it means the host has said everything.
    fn complete(&self) -> bool {
        self.version.is_some() && self.quota.is_some()
    }
}

fn collect(
    name: &str,
    rx: mpsc::Receiver<Stage>,
    deadline: Instant,
    max_age: chrono::Duration,
) -> Value {
    let mut got = Gathered::default();
    while !got.complete() {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(stage) => got.take(stage),
            Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    host_row(name, got, max_age)
}

fn host_row(name: &str, got: Gathered, max_age: chrono::Duration) -> Value {
    let (reachability, version, reason, checked_at) = match &got.version {
        Some((Ok(v), at)) => (Reachability::Reachable, Some(v.clone()), None, *at),
        Some((Err(e @ AgentHostError::Unreachable { .. }), at)) => {
            (Reachability::Unreachable, None, Some(short(e)), *at)
        }
        // The host answered with an error: reachable enough to refuse, not enough to trust.
        Some((Err(e), at)) => (Reachability::Unknown, None, Some(short(e)), *at),
        None => (
            Reachability::Unknown,
            None,
            Some(TIMED_OUT.to_string()),
            Utc::now(),
        ),
    };
    let up = reachability == Reachability::Reachable;
    let (agents, agents_error) = agents_part(up, got.agents);
    let mut row = json!({
        "host": name,
        "reachability": reachability,
        "checked_at": checked_at,
        "version": version,
        "reason": reason,
        "reason_kind": reason.as_deref().filter(|_| !up).map(crate::machines::offline_reason),
        "agents": agents,
        "agents_error": agents_error,
        "harnesses": if up { json!(got.harnesses) } else { Value::Null },
        "desk": with_terminals_host(desk_part(up, got.desk), name),
        "quota": quota_part(got.quota, max_age),
    });
    // Whether HQ is holding this computer awake for a live job, said only when it is asking.
    let awake = super::awake_hold::overview_field(name, Utc::now().timestamp());
    if !awake.is_null() {
        row["awake"] = awake;
    }
    row
}

/// Agents are listed only for a host that answered; a failure of just this step is said, not
/// hidden behind an empty list.
fn agents_part(up: bool, agents: Option<Result<Vec<Value>, AgentHostError>>) -> (Value, Value) {
    if !up {
        return (Value::Null, Value::Null);
    }
    match agents {
        Some(Ok(rows)) => (json!(rows), Value::Null),
        Some(Err(e)) => (Value::Null, json!(short(&e))),
        None => (Value::Null, json!(MISSING_STAGE)),
    }
}

/// What the desktop app on the host shows in its own terminals (the owner's shells and the agents
/// in them, which are not HQ's helpers). `null` for a host that has no desktop app to look at.
fn desk_part(up: bool, desk: Option<Result<Value, AgentHostError>>) -> Value {
    if !up {
        return Value::Null;
    }
    match desk {
        Some(Ok(look)) => look,
        Some(Err(AgentHostError::Api { code, .. })) if code == "unknown_method" => json!({
            "app": "unknown",
            "reason": "this host's program is too old to say what its desktop app shows; update it with host_update",
        }),
        Some(Err(AgentHostError::Api { code, .. })) if code == "unsupported" => Value::Null,
        Some(Err(e)) => json!({ "app": "unknown", "reason": short(&e) }),
        None => json!({ "app": "unknown", "reason": MISSING_STAGE }),
    }
}

/// Where to look at those terminals and type into them: the host named `<host>:desk`, which
/// `host_agents`, `host_read` and `host_send` take like any other. Said only where the app is
/// (or lately was) there.
fn with_terminals_host(mut desk: Value, host: &str) -> Value {
    let app = desk.get("app").and_then(Value::as_str).unwrap_or_default();
    if matches!(app, "running" | "stale") {
        desk["terminals_host"] = json!(format!("{host}{}", super::agent_host::DESK_SUFFIX));
    }
    desk
}

fn quota_part(quota: Option<QuotaOutcome>, max_age: chrono::Duration) -> Value {
    let Some(q) = quota else {
        return json!({ "status": QuotaStatus::CheckFailed, "reason": MISSING_STAGE, "rows": [] });
    };
    if let Some(why) = &q.failed {
        return json!({ "status": QuotaStatus::CheckFailed, "reason": why, "rows": [] });
    }
    if !q.enabled {
        return json!({ "enabled": false, "rows": [] });
    }
    let rows: Vec<Value> = q
        .lanes
        .iter()
        .flat_map(|l| lane_rows(l, q.host_error.as_deref(), max_age))
        .collect();
    json!({ "enabled": true, "host_error": q.host_error, "rows": rows })
}

/// One row per window; a lane with no window is one row that says why.
fn lane_rows(l: &LaneView, host_error: Option<&str>, max_age: chrono::Duration) -> Vec<Value> {
    let status = quota_status(l, host_error.is_some(), max_age);
    let base = |metric: Value, units: Value, value: Value, remaining: Value, resets: Value| {
        json!({
            "lane": l.lane,
            "account": l.account,
            "status": status,
            "metric": metric,
            "units": units,
            "used": value,
            "remaining": remaining,
            "resets_at": resets,
            "observed_at": l.observed_at,
            "age_seconds": l.age_seconds,
            "source": l.source,
            "confidence": l.confidence,
            "reason": l.reason,
        })
    };
    if l.windows.is_empty() {
        return vec![base(
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
        )];
    }
    l.windows
        .iter()
        .map(|w| {
            let metric = json!(w.window.kind);
            let units = w.window.used_percent.map(|_| "percent_used");
            let used = if w.expired {
                None
            } else {
                w.window.used_percent
            };
            base(
                metric,
                json!(units),
                json!(used),
                json!(w.window.remaining),
                json!(w.window.resets_at),
            )
        })
        .collect()
}

/// Live only when it was taken recently enough; anything older is stale whatever the source says.
pub fn quota_status(l: &LaneView, host_failed: bool, max_age: chrono::Duration) -> QuotaStatus {
    let too_old = l.age_seconds > max_age.num_seconds();
    match l.confidence {
        Confidence::Stale => QuotaStatus::Stale,
        Confidence::Live if too_old || host_failed => QuotaStatus::Stale,
        Confidence::Live => QuotaStatus::Available,
        // The ledger source means the lane has no balance API at all, which is not a failure.
        Confidence::Unknown if l.source == QuotaSource::Ledger => QuotaStatus::NotExposed,
        Confidence::Unknown => QuotaStatus::CheckFailed,
    }
}

/// The error without the host's own wrapping noise, short enough for a table cell.
fn short(e: &AgentHostError) -> String {
    const MAX: usize = 200;
    let text = match e {
        AgentHostError::Unreachable { detail, .. } => detail.clone(),
        AgentHostError::Api { code, message } => format!("{code}: {message}"),
    };
    text.chars().take(MAX).collect()
}

/// Read-only snapshot of every host. It asks the hosts; it never scans a filesystem.
pub struct HostOverviewTool {
    db: std::sync::Arc<Database>,
}

impl HostOverviewTool {
    pub fn new(db: std::sync::Arc<Database>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl HqTool for HostOverviewTool {
    fn name(&self) -> &str {
        "host_overview"
    }
    fn description(&self) -> &str {
        "One read-only snapshot of every configured computer. `mode: brief` is the short answer to what is connected and what can run where: one row each with reachability, build, whether a helper can start there, its agents, and what would fix it. The other modes give everything: whether it answers now (never assumed from config), version, its coding agents, the desktop app's own terminals (`desk`; `terminals_host` names the host for host_agents, host_read and host_send), programs it can start, lane allowances with status and observed_at, `machines` facts, what is wrong with HQ itself (`runs_well`, `room`) and how night testing went (`night_tests`). Reachable does not mean an agent is signed in. It reads no files and no credentials. `cached` (default) reuses recent readings; `refresh` asks now. For allowance only, call allowance."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "mode": { "type": "string", "enum": ["brief", "cached", "refresh"], "default": "cached", "description": "brief: one row per computer; cached: everything, recent readings; refresh: ask the hosts now" }
            }
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    fn is_read_only(&self) -> bool {
        true
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let caller = crate::device_state::access::classify(&args);
        let (refresh, short) = match arg_str(&args, "mode").as_str() {
            "" | "cached" => (false, false),
            "refresh" => (true, false),
            "brief" => (false, true),
            other => bail!("mode must be 'brief', 'cached' or 'refresh', not '{other}'"),
        };
        let inputs = Inputs {
            db: self.db.clone(),
            cfg: HqConfig::load_cached()?,
            refresh,
            bounds: Bounds::default(),
        };
        let hosts = all_hosts()?;
        let mut out = blocking(move || overview(hosts, &inputs)).await?;
        let outside = matches!(caller, crate::device_state::access::Caller::Outside(_));
        if short {
            return Ok(brief::brief(&out, hq_core::build_info::version(), !outside));
        }
        if outside {
            withhold_machine_state(&mut out);
        }
        Ok(out)
    }
}

mod brief;
#[cfg(test)]
mod tests;

/// The host tools together with the overview, lane quota and helper setup tools. The overview
/// reads lane quotas and harness specs, so it lives above `agent_host` and callers use this
/// function instead of `agent_host::tools::create_host_tools` alone.
pub fn create_host_tools_with_extras(db: Arc<Database>) -> Vec<Box<dyn HqTool>> {
    create_host_tools_in_chat(db, None)
}

/// The same tools for a session that answers one web chat, so what it starts (a `pr_watch`, a
/// background run) reports back there.
pub fn create_host_tools_in_chat(
    db: Arc<Database>,
    owner_thread: Option<String>,
) -> Vec<Box<dyn HqTool>> {
    let mut tools = crate::agent_host::tools::create_host_tools(db.clone());
    tools.push(Box::new(HostOverviewTool::new(db.clone())));
    tools.push(Box::new(crate::device_state::DeviceStateTool::new(
        db.clone(),
    )));
    tools.push(Box::new(crate::device_apps::DeviceAppsTool::new(
        db.clone(),
    )));
    tools.push(Box::new(crate::allowance::AllowanceTool::new(db.clone())));
    tools.push(Box::new(crate::helper_setup::HelperSetupTool::new(
        db.clone(),
    )));
    tools.push(Box::new(crate::host_update::HostUpdateTool::new(
        db.clone(),
    )));
    tools.push(Box::new(crate::host_clean::HostCleanTool::new(db.clone())));
    tools.push(Box::new(crate::host_fix::HostFixTool::new(db.clone())));
    tools.push(Box::new(crate::kibiina_circle::KibiinaCircleTool::new()));
    tools.push(Box::new(crate::host_undo::HostUndoTool::new(db.clone())));
    tools.push(Box::new(crate::desktop_mod::DesktopModTool::new()));
    tools.push(Box::new(crate::e2e::E2eTool::new().with_db(db.clone())));
    tools.push(Box::new(crate::phone_adb::PhoneAdbTool::new()));
    tools.push(Box::new(crate::phone_hotspot::PhoneHotspotTool));
    tools.push(Box::new(crate::job_card::JobCardTool::new(db.clone())));
    tools.push(Box::new(crate::charter::CharterTool::new(db.clone())));
    tools.push(Box::new(
        crate::host_run::HostRunTool::new()
            .with_db(db.clone())
            .in_chat(owner_thread.clone()),
    ));
    tools.push(Box::new(crate::host_terminal::HostTerminalTool));
    tools.push(Box::new(crate::my_tool::MyTool::new(db.clone())));
    tools.push(Box::new(crate::pr_merge::PrMergeTool::new(db.clone())));
    tools.push(Box::new(
        crate::pr_watch::PrWatchTool::new(db).with_owner_thread(owner_thread),
    ));
    tools
}
