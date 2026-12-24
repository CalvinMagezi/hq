//! MCP tools over hosts. They see every agent on a host, including ones
//! a person started by hand. All are read-only except `host_send`, the one
//! way to prompt such an agent (sessions HQ launched go through
//! `harness_session_*`), and `host_lockdown`, the kill switch.

use super::{AgentStatus, HostBackend, all_hosts, blocking, host};
use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::{arg_str, arg_str_list};
use serde_json::{Value, json};
use std::sync::Arc;

const DEFAULT_READ_LINES: usize = 60;
const MAX_READ_LINES: usize = 1000;
/// Screen lines returned when `host_send` refuses text for a blocked agent.
const BLOCKED_SCREEN_LINES: usize = 40;

pub struct HostListTool;

#[async_trait]
impl HqTool for HostListTool {
    fn name(&self) -> &str {
        "host_list"
    }
    fn description(&self) -> &str {
        "List the machines HQ can run coding agents on through the host (this machine plus any configured remote such as a laptop, and every computer paired with `hq bridge pair`) and whether each is reachable right now. Each row says how it is reached (`transport`: native, bridge, tcp or ssh) and how to take it off the list (`remove`)."
    }
    fn parameters(&self) -> Value {
        json!({ "type": "object", "properties": {} })
    }
    fn category(&self) -> &str {
        "harness"
    }
    fn is_read_only(&self) -> bool {
        true
    }
    async fn execute(&self, _args: Value) -> Result<Value> {
        let hosts = all_hosts()?;
        let rows = blocking(move || {
            let how = HowReached::load();
            hosts
                .iter()
                .map(|h| {
                    let mut row = host_status(h.as_ref());
                    how.annotate(h.name(), &mut row);
                    row
                })
                .collect::<Vec<_>>()
        })
        .await?;
        Ok(json!({ "hosts": rows }))
    }
}

/// Where each host in the list comes from, so a row says how it is reached and how to remove it.
struct HowReached {
    configured: std::collections::HashMap<String, (hq_core::config::HostTransport, bool)>,
    setup: Vec<String>,
}

impl HowReached {
    fn load() -> Self {
        let configured = HqConfig::load_cached()
            .map(|c| {
                c.agent_host
                    .hosts
                    .iter()
                    .map(|(name, h)| (name.clone(), (h.transport, loopback(h.addr.as_deref()))))
                    .collect()
            })
            .unwrap_or_default();
        let setup = super::bridge_hosts::load()
            .into_iter()
            .map(|h| h.name)
            .collect();
        Self { configured, setup }
    }

    /// Adds `transport` and `remove` to a host row. A host written under `agent_host.hosts` wins
    /// over a bridge one of the same name, so it is looked up first.
    fn annotate(&self, name: &str, row: &mut Value) {
        let (transport, remove) = if name == hq_core::config::NATIVE_HOST {
            ("native", "built in; it cannot be removed".to_string())
        } else if let Some((transport, bridge)) = self.configured.get(name) {
            let how = match (transport, bridge) {
                (hq_core::config::HostTransport::Tcp, true) => "bridge",
                (hq_core::config::HostTransport::Tcp, false) => "tcp",
                (hq_core::config::HostTransport::Ssh, _) => "ssh",
            };
            (
                how,
                format!("delete agent_host.hosts.{name} from the config (config_edit)"),
            )
        } else if self.setup.iter().any(|n| n == name) {
            (
                "bridge",
                "`hq bridge revoke <peer id>` takes the paired computer off, and with it this host"
                    .to_string(),
            )
        } else {
            ("unknown", String::new())
        };
        row["transport"] = json!(transport);
        if !remove.is_empty() {
            row["remove"] = json!(remove);
        }
    }
}

fn loopback(addr: Option<&str>) -> bool {
    addr.and_then(|a| a.parse::<std::net::SocketAddr>().ok())
        .is_some_and(|a| a.ip().is_loopback())
}

/// Marks a host row whose running code is older than the installed `hq`.
pub fn add_stale(row: &mut Value, stale: Option<bool>) {
    if stale == Some(true) {
        row["binary_stale"] = json!(true);
        row["restart_note"] = json!(super::backend::STALE_HOST_NOTE);
    }
}

fn host_status(h: &dyn HostBackend) -> Value {
    match h.version() {
        Ok(version) => {
            let lockdown = h.lockdown_status().unwrap_or(Value::Null);
            let mut row = json!({ "host": h.name(), "reachable": true, "host_version": version, "lockdown": lockdown });
            add_stale(&mut row, h.binary_stale());
            row
        }
        Err(e) => json!({ "host": h.name(), "reachable": false, "error": e.to_string() }),
    }
}

/// The kill switch over HQ: stops every agent on one host, or on all of them,
/// and leaves each refusing new starts until it is unlocked on that machine.
pub struct HostLockdownTool;

#[async_trait]
impl HqTool for HostLockdownTool {
    fn name(&self) -> &str {
        "host_lockdown"
    }
    fn description(&self) -> &str {
        "Emergency stop for coding agents: on a host (default every host) stop every agent it runs, including ones HQ did not start, and refuse every new start, resume and restart until someone at that machine runs `hq host unlock`. HQ cannot unlock a host. Use when agents are starting that nobody asked for, or one is doing harm. The host forgets the stopped agents so unlocking restarts none of them; their transcripts stay, and harness_session_resume can bring one back on purpose. A host that cannot be reached is reported as not locked; lock it there with `hq host lockdown`."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "reason": { "type": "string", "description": "Why, kept with the lockdown and shown on that machine" },
                "host": { "type": "string", "description": "One host from host_list. Omit to lock every host." }
            },
            "required": ["reason"]
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let reason = arg_str(&args, "reason");
        if reason.trim().is_empty() {
            bail!("reason is required");
        }
        let named = arg_str(&args, "host");
        let named = (!named.is_empty()).then_some(named);
        blocking(move || lock_down(named.as_deref(), &reason)).await?
    }
}

/// Locks one host, or every host when `named` is `None`, all at once so an
/// unreachable one does not hold up the rest. Blocks on the hosts; call it from
/// a blocking thread. Shared by `host_lockdown` and the web app's stop button.
pub fn lock_down(named: Option<&str>, reason: &str) -> Result<Value> {
    let hosts = match named {
        Some(name) => vec![host(Some(name))?],
        // An unreadable config must not leave this machine running: lock its own host at least.
        None => all_hosts()
            .or_else(|_| super::build(&Default::default(), super::NATIVE_HOST).map(|h| vec![h]))?,
    };
    let rows: Vec<Value> = std::thread::scope(|scope| {
        let pending: Vec<_> = hosts
            .iter()
            .map(|h| {
                let worker = scope.spawn(move || match h.lockdown(reason) {
                    Ok(held) => json!({ "host": h.name(), "locked": true, "lockdown": held }),
                    Err(e) => json!({ "host": h.name(), "locked": false, "error": e.to_string() }),
                });
                (h.name().to_string(), worker)
            })
            .collect();
        pending
            .into_iter()
            .map(|(name, worker)| {
                worker
                    .join()
                    .unwrap_or_else(|_| json!({ "host": name, "locked": false, "error": "the lockdown call panicked" }))
            })
            .collect()
    });
    let all_locked = rows.iter().all(|r| r["locked"] == true);
    Ok(json!({ "all_locked": all_locked, "hosts": rows }))
}

pub struct HostAgentsTool {
    db: Arc<Database>,
}

#[async_trait]
impl HqTool for HostAgentsTool {
    fn name(&self) -> &str {
        "host_agents"
    }
    fn description(&self) -> &str {
        "List coding agents the host sees on a host (default: every host), with live status (idle, working, blocked, done), working directory and pane title. Includes agents a person started by hand; `hq_session_id` is set only for sessions HQ launched. Use host_read to look at one. Write `<host>:desk` (for example `mac:desk`) to list what runs in the desktop app's own terminals on that computer: the owner's shells and agents, not HQ's helpers."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "host": { "type": "string", "description": "Host name from host_list. Omit for all hosts." }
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
        let hosts = match arg_str(&args, "host").as_str() {
            "" => all_hosts()?,
            name => vec![host(Some(name))?],
        };
        let managed = managed_names(&self.db)?;
        let rows = blocking(move || {
            hosts
                .iter()
                .map(|h| agents_on(h, &managed))
                .collect::<Vec<_>>()
        })
        .await?;
        Ok(json!({ "hosts": rows }))
    }
}

/// (host, agent name) -> session id for every running HQ session.
pub(crate) fn managed_names(db: &Database) -> Result<Vec<(String, String, String)>> {
    let rows = db.with_conn(|c| hq_db::harness_sessions_registry::list(c, Some("running"), 200))?;
    Ok(rows
        .into_iter()
        .map(|r| (r.host, r.agent_name, r.id))
        .collect())
}

fn agents_on(h: &dyn HostBackend, managed: &[(String, String, String)]) -> Value {
    match h.agents() {
        Ok(agents) => {
            json!({ "host": h.name(), "reachable": true, "agents": agent_rows(h.name(), &agents, managed) })
        }
        Err(e) => json!({ "host": h.name(), "reachable": false, "error": e.to_string() }),
    }
}

/// Agent rows with `hq_session_id` set for the ones HQ launched.
pub(crate) fn agent_rows(
    host: &str,
    agents: &[super::AgentInfo],
    managed: &[(String, String, String)],
) -> Vec<Value> {
    agents
        .iter()
        .map(|a| {
            let session = managed
                .iter()
                .find(|(h, name, _)| h == host && a.name.as_deref() == Some(name))
                .map(|(_, _, id)| id.clone());
            let mut row = serde_json::to_value(a).unwrap_or(Value::Null);
            row["hq_session_id"] = json!(session);
            row
        })
        .collect()
}

pub struct HostReadTool;

#[async_trait]
impl HqTool for HostReadTool {
    fn name(&self) -> &str {
        "host_read"
    }
    fn description(&self) -> &str {
        "Read recent terminal output of any agent the host shows on a host, by agent name or pane id from host_agents. Read-only; does not disturb the agent. Works on the desktop app's terminals as `<host>:desk`. Pass `target: \"all\"` to check in on every agent on the host at once: each one's state and its last few lines (a short tail, up to 12 agents)."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "host": { "type": "string", "description": "Host name (default: the configured default host)" },
                "target": { "type": "string", "description": "Agent name or pane id, e.g. 'w2:p1'" },
                "lines": { "type": "integer", "default": DEFAULT_READ_LINES }
            },
            "required": ["target"]
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    fn is_read_only(&self) -> bool {
        true
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let host_arg = arg_str(&args, "host");
        let target = arg_str(&args, "target");
        let lines = args
            .get("lines")
            .and_then(Value::as_u64)
            .map_or(DEFAULT_READ_LINES, |n| n as usize)
            .clamp(1, MAX_READ_LINES);
        let h = host(Some(host_arg.as_str()).filter(|s| !s.is_empty()))?;
        let name = h.name().to_string();
        if target == "all" {
            let tail = args
                .get("lines")
                .and_then(Value::as_u64)
                .map_or(CHECK_IN_LINES, |n| n as usize)
                .clamp(1, MAX_CHECK_IN_LINES);
            return blocking(move || check_in(h.as_ref(), tail)).await?;
        }
        let t = target.clone();
        let text = blocking(move || h.read(&t, lines)).await??;
        Ok(json!({ "host": name, "target": target, "output": text }))
    }
}

/// Lines of each agent's screen a check-in carries when the caller does not say.
const CHECK_IN_LINES: usize = 15;
const MAX_CHECK_IN_LINES: usize = 40;
/// Most agents one check-in reads, so a crowded desk stays a short reply.
const MAX_CHECK_IN_AGENTS: usize = 12;

/// Every agent on `h` with its state and the end of its screen: the one call behind "check in on
/// my terminals". An agent whose screen cannot be read says so in its own row.
fn check_in(h: &dyn HostBackend, tail: usize) -> Result<Value> {
    let agents = h.agents()?;
    let total = agents.len();
    let rows: Vec<Value> = agents
        .iter()
        .take(MAX_CHECK_IN_AGENTS)
        .map(|a| {
            let output = h.read(&a.pane_id, tail);
            json!({
                "target": a.pane_id,
                "agent": a.kind,
                "status": a.status,
                "cwd": a.cwd,
                "output": output.as_deref().unwrap_or_default(),
                "read_error": output.as_ref().err().map(|e| e.to_string()),
            })
        })
        .collect();
    Ok(json!({
        "host": h.name(),
        "agents": rows,
        "not_shown": total.saturating_sub(rows.len()),
    }))
}

pub struct HostSendTool;

#[async_trait]
impl HqTool for HostSendTool {
    fn name(&self) -> &str {
        "host_send"
    }
    fn description(&self) -> &str {
        "Prompt or steer an existing agent on a host, including one a person started by hand (pane id or agent name from host_agents). Pass `text` to submit a prompt or `keys` to press logical keys (enter, esc, down, ctrl+c); exactly one. Text is refused while the agent is blocked at a dialog; the screen comes back so you can answer it with keys. For sessions HQ launched, prefer harness_session_send. On `<host>:desk` it types into the owner's own terminals: do it only when the owner asked, press ctrl+c to interrupt, and say when you stop so they take back over."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "host": { "type": "string", "description": "Host name from host_list" },
                "target": { "type": "string", "description": "Pane id (e.g. 'w37:p4') or agent name" },
                "text": { "type": "string", "description": "Prompt to submit" },
                "keys": { "type": "array", "items": { "type": "string" }, "description": "Logical keys to press instead of text, e.g. [\"down\", \"enter\"]" }
            },
            "required": ["host", "target"]
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    // It can type into panes a person started by hand, so only a live chat
    // turn may use it; a watch or scheduled firing never should.
    fn requires_live_user_turn(&self) -> bool {
        true
    }
    fn checks_arguments(&self) -> bool {
        true
    }
    async fn cannot_run_now(&self, args: &Value) -> Option<String> {
        let host = arg_str(args, "host");
        if host.is_empty() {
            return None;
        }
        crate::host_ready::blocked(&host, crate::host_ready::Needs::Unlocked).await
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let host_arg = arg_str(&args, "host");
        let target = arg_str(&args, "target");
        let text = arg_str(&args, "text");
        let keys = arg_str_list(&args, "keys");
        crate::spawned_marker::spawned_may_target(&args, &target)?;
        if host_arg.is_empty() || target.is_empty() {
            bail!("`host` and `target` are required; host_list and host_agents list them");
        }
        if text.is_empty() == keys.is_empty() {
            bail!("pass exactly one of `text` (a prompt) or `keys` (logical keys)");
        }
        let h = host(Some(&host_arg))?;
        blocking(move || send_to(&h, &target, &text, &keys)).await?
    }
}

/// Checks the target first so a stale pane id or a sleeping host sends nothing.
pub(crate) fn send_to(
    h: &dyn HostBackend,
    target: &str,
    text: &str,
    keys: &[String],
) -> Result<Value> {
    // Typing into the owner's own shell has its own asking rules, which this tool does not apply.
    if hq_host::is_terminal_name(target) {
        bail!(
            "{target} is one of HQ's own terminals: type into it with host_terminal, nothing sent"
        );
    }
    let agent = match h.agent(target) {
        Err(e) if e.is_unreachable() => bail!("host {} unreachable, nothing sent", h.name()),
        Err(e) => return Err(e.into()),
        Ok(None) => bail!(
            "unknown or stale target '{target}' on host {}, nothing sent",
            h.name()
        ),
        Ok(Some(agent)) => agent,
    };
    if agent.status == AgentStatus::Blocked && keys.is_empty() {
        let screen = h.read(target, BLOCKED_SCREEN_LINES).unwrap_or_default();
        bail!(
            "'{target}' is blocked at a dialog, so the text was not sent. Answer it with `keys`. Screen:\n{}",
            screen.trim_end()
        );
    }
    let note = if keys.is_empty() {
        crate::agent_host::prompt_note(h.submit(target, text)?)
    } else {
        h.send_keys(target, keys)?;
        None
    };
    Ok(json!({
        "host": h.name(),
        "pane_id": agent.pane_id,
        "workspace_id": agent.workspace_id,
        "title": agent.title,
        "cwd": agent.cwd,
        "status_before": agent.status,
        "note": note,
    }))
}

/// Pairs a machine with this HQ from the join code it printed.
pub struct HostAddTool;

#[async_trait]
impl HqTool for HostAddTool {
    fn name(&self) -> &str {
        "host_add"
    }
    fn description(&self) -> &str {
        "Add a machine as a host for coding agents over the older ssh route (it needs a tailnet). To add a new computer, run `hq bridge pair` on it instead: that needs no tailnet and sets it up in one go. Give the join code that `hq host join` printed on that machine. This creates a key for it, records it in the config, and returns the one command (`hq host authorize ...`) to run on that machine so it accepts this HQ. Then call host_check."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "join": { "type": "string", "description": "The join code, starting with hqjoin1." },
                "gateway_addr": { "type": "string", "description": "This HQ's tailnet address as the machine will see it (ssh route only). Found automatically when tailscale runs here." },
                "replace": { "type": "boolean", "description": "Replace a host of the same name that points elsewhere. Without it that is refused." }
            },
            "required": ["join"]
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    fn checks_arguments(&self) -> bool {
        true
    }
    #[cfg(not(unix))]
    async fn execute(&self, _args: Value) -> Result<Value> {
        bail!("pairing a coding-agent host is not available on this platform; use Full HQ in WSL2")
    }
    #[cfg(unix)]
    async fn execute(&self, args: Value) -> Result<Value> {
        let join = arg_str(&args, "join");
        let gateway = Some(arg_str(&args, "gateway_addr")).filter(|g| !g.is_empty());
        let replace = args.get("replace").and_then(Value::as_bool) == Some(true);
        let added = blocking(move || super::pairing::add_host(&join, gateway.as_deref(), replace))
            .await??;
        Ok(json!({
            "host": added.name,
            "ssh": added.ssh,
            "config_changed": added.config_changed,
            "replaced": added.replaced,
            "run_on_the_machine": added.authorize_command,
            "next": format!("Run that command on the machine, then call host_check with host '{}'.", added.name),
        }))
    }
}

/// Says whether a host answers, and what to do when it does not.
pub struct HostCheckTool;

#[async_trait]
impl HqTool for HostCheckTool {
    fn name(&self) -> &str {
        "host_check"
    }
    fn description(&self) -> &str {
        "Check that a host answers: reachable or not, its version, and the likely fix when it does not. Use after host_add and the authorize command."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": { "host": { "type": "string", "description": "The host name from host_add or host_list" } },
            "required": ["host"]
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    fn is_read_only(&self) -> bool {
        true
    }
    #[cfg(not(unix))]
    async fn execute(&self, _args: Value) -> Result<Value> {
        bail!("coding-agent hosts are not available on this platform; use Full HQ in WSL2")
    }
    #[cfg(unix)]
    async fn execute(&self, args: Value) -> Result<Value> {
        let name = arg_str(&args, "host");
        if name.is_empty() {
            bail!("host is required");
        }
        blocking(move || super::pairing::check_host(&name)).await
    }
}

pub fn create_host_tools(db: Arc<Database>) -> Vec<Box<dyn HqTool>> {
    vec![
        Box::new(HostAddTool),
        Box::new(HostCheckTool),
        Box::new(HostListTool),
        Box::new(HostLockdownTool),
        Box::new(HostAgentsTool { db }),
        Box::new(HostReadTool),
        Box::new(HostSendTool),
    ]
}

#[cfg(test)]
mod how_reached_tests {
    use super::*;
    use hq_core::config::HostTransport;

    #[test]
    fn a_row_says_how_it_is_reached_and_how_to_remove_it() {
        let how = HowReached {
            configured: [
                ("old-ssh".to_string(), (HostTransport::Ssh, false)),
                ("by-hand".to_string(), (HostTransport::Tcp, true)),
            ]
            .into(),
            setup: vec!["air".into()],
        };
        let row = |name: &str| {
            let mut row = json!({ "host": name });
            how.annotate(name, &mut row);
            row
        };
        assert_eq!(row("native")["transport"], "native");
        assert_eq!(row("old-ssh")["transport"], "ssh");
        assert_eq!(row("by-hand")["transport"], "bridge");
        let air = row("air");
        assert_eq!(air["transport"], "bridge");
        assert!(air["remove"].as_str().unwrap().contains("hq bridge revoke"));
        assert_eq!(row("ghost")["transport"], "unknown");
        assert!(row("ghost").get("remove").is_none());
    }
}

#[cfg(all(test, unix))]
mod check_in_tests {
    use super::*;
    use crate::agent_host::NativeBackend;
    use hq_host::{Host as RealHost, Server, SpawnSpec};

    #[test]
    fn a_check_in_reads_every_agent_and_says_how_many_it_left_out() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("run");
        let host = Arc::new(RealHost::new().with_state_dir(&dir));
        let server = Server::bind(&dir, host.clone()).unwrap();
        let stop = server.stop_handle();
        let thread = std::thread::spawn(move || server.serve());
        for i in 0..(MAX_CHECK_IN_AGENTS + 2) {
            host.spawn(SpawnSpec::new(
                format!("t{i}"),
                vec!["sh".into(), "-c".into(), format!("echo pane-{i}; sleep 30")],
                std::env::temp_dir(),
            ))
            .unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(600));
        let backend = NativeBackend::new(&dir);
        let seen = check_in(&backend, 5).unwrap();
        assert_eq!(
            seen["agents"].as_array().unwrap().len(),
            MAX_CHECK_IN_AGENTS
        );
        assert_eq!(seen["not_shown"], 2);
        let all = seen["agents"].as_array().unwrap();
        assert!(
            all.iter()
                .any(|a| a["output"].as_str().unwrap_or_default().contains("pane-")),
            "{seen}"
        );
        assert!(all.iter().all(|a| a["read_error"].is_null()), "{seen}");
        stop.stop();
        let _ = thread.join();
        host.shutdown();
    }
}
