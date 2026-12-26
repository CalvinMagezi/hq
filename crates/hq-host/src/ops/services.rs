//! HQ's own services on this machine, from a fixed list of names, and restarting one.

use hq_core::machine_ops::{OpResult, Outcome, Service};

use super::{Env, Machine, Platform, busy_refusal, result};

/// Launch agents `hq` installs, by service id. The bridge has two labels: the one
/// `hq bridge setup` writes and the one the desktop app's install uses.
const MAC_AGENTS: &[(&str, &str)] = &[
    ("host", "com.hq.host"),
    ("bridge", "com.hq.bridge"),
    ("bridge", "com.agent-hq.bridge"),
    ("daemon", "com.agent-hq.hq-all"),
];
/// User units `hq` installs, by service id.
const LINUX_UNITS: &[(&str, &str)] = &[
    ("host", "hq-host.service"),
    ("bridge", "hq-bridge.service"),
    ("daemon", "agent-hq-daemon.service"),
    ("relay", "agent-hq-relay.service"),
];
/// A server's HQ, installed for the whole machine. Seen here, restarted only by an administrator.
const LINUX_SYSTEM_UNIT: (&str, &str) = ("daemon", "hq.service");

const BY_HAND: &str = "the helper host was started by hand and cannot replace itself, so nothing would start it again";

/// One installed service.
pub(super) struct Found {
    pub id: &'static str,
    pub unit: &'static str,
    pub system: bool,
    /// Known to the service manager now (a launch agent can be installed and not loaded).
    loaded: bool,
    pub running: bool,
    pub pid: Option<u32>,
}

/// `key = value` in `launchctl print` output.
pub(super) fn launchctl_field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines()
        .map(str::trim)
        .find_map(|l| l.strip_prefix(name)?.strip_prefix(" = "))
}

fn property<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|l| l.strip_prefix(name)?.strip_prefix('='))
        .map(str::trim)
}

fn mac_domain(env: &Env) -> String {
    format!("gui/{}", env.uid)
}

fn plist(env: &Env, label: &str) -> std::path::PathBuf {
    env.home
        .join("Library/LaunchAgents")
        .join(format!("{label}.plist"))
}

fn mac_service(
    env: &Env,
    machine: &dyn Machine,
    id: &'static str,
    label: &'static str,
) -> Option<Found> {
    let target = format!("{}/{label}", mac_domain(env));
    let printed = machine
        .run(&["launchctl", "print", &target])
        .ok()
        .filter(|r| r.ok);
    let loaded = printed.is_some();
    if !loaded && !plist(env, label).is_file() {
        return None;
    }
    let text = printed.map(|r| r.stdout).unwrap_or_default();
    let pid = launchctl_field(&text, "pid").and_then(|p| p.parse().ok());
    Some(Found {
        id,
        unit: label,
        system: false,
        loaded,
        running: launchctl_field(&text, "state") == Some("running"),
        pid,
    })
}

fn linux_service(
    machine: &dyn Machine,
    id: &'static str,
    unit: &'static str,
    system: bool,
) -> Option<Found> {
    let mut argv = vec!["systemctl"];
    if !system {
        argv.push("--user");
    }
    argv.extend([
        "show",
        unit,
        "-p",
        "LoadState",
        "-p",
        "ActiveState",
        "-p",
        "MainPID",
    ]);
    let text = machine.run(&argv).ok().filter(|r| r.ok)?.stdout;
    (property(&text, "LoadState") == Some("loaded")).then(|| Found {
        id,
        unit,
        system,
        loaded: true,
        running: property(&text, "ActiveState") == Some("active"),
        pid: property(&text, "MainPID")
            .and_then(|p| p.parse().ok())
            .filter(|p| *p > 0),
    })
}

/// The services installed here, one per id.
pub(super) fn discover(env: &Env, machine: &dyn Machine) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    let has = |found: &[Found], id: &str| found.iter().any(|f| f.id == id);
    match env.platform {
        Platform::Mac => {
            for (id, label) in MAC_AGENTS {
                if !has(&found, id)
                    && let Some(service) = mac_service(env, machine, id, label)
                {
                    found.push(service);
                }
            }
        }
        Platform::Linux => {
            for (id, unit) in LINUX_UNITS {
                if let Some(service) = linux_service(machine, id, unit, false) {
                    found.push(service);
                }
            }
            let (id, unit) = LINUX_SYSTEM_UNIT;
            if !has(&found, id)
                && let Some(service) = linux_service(machine, id, unit, true)
            {
                found.push(service);
            }
        }
        Platform::Other => {}
    }
    found
}

/// Whether the host answering now is the one its service manager runs, so ending it brings it back.
pub(super) fn host_is_managed(env: &Env, found: &[Found]) -> bool {
    found
        .iter()
        .any(|f| f.id == "host" && f.pid == Some(env.self_pid))
}

/// Why `service` cannot be restarted, or nothing. `reloads` is for a host no service manager
/// runs: one that can become the build on disk by itself needs nothing to start it again.
fn why_not(env: &Env, found: &[Found], service: &Found, reloads: bool) -> String {
    if service.system {
        return "it runs as a system service, so only an administrator on the computer can restart it".into();
    }
    if service.id == "host" && !host_is_managed(env, found) && !reloads {
        return "the helper host answering now was not started by its service manager and cannot replace itself, so nothing would start it again".into();
    }
    String::new()
}

/// Asked only of a host no service manager runs: it runs the file on disk to find out.
fn reloads_by_hand(env: &Env, machine: &dyn Machine, found: &[Found]) -> bool {
    !host_is_managed(env, found) && machine.host_reloads()
}

pub(super) fn view(env: &Env, machine: &dyn Machine, found: &[Found]) -> Vec<Service> {
    let reloads = reloads_by_hand(env, machine, found);
    let mut out: Vec<Service> = found
        .iter()
        .map(|f| {
            let why_not = why_not(env, found, f, reloads);
            Service {
                id: f.id.into(),
                // This host is answering, so it runs, whatever the service manager thinks.
                running: f.running || f.id == "host",
                can_restart: why_not.is_empty(),
                why_not,
            }
        })
        .collect();
    if !out.iter().any(|s| s.id == "host") {
        out.insert(
            0,
            Service {
                id: "host".into(),
                running: true,
                can_restart: reloads,
                why_not: if reloads {
                    String::new()
                } else {
                    BY_HAND.into()
                },
            },
        );
    }
    out
}

/// The fixed command that restarts one of HQ's own services.
pub(super) fn restart_argv(env: &Env, service: &Found) -> Vec<String> {
    match env.platform {
        Platform::Mac if service.loaded => vec![
            "launchctl".into(),
            "kickstart".into(),
            "-k".into(),
            format!("{}/{}", mac_domain(env), service.unit),
        ],
        Platform::Mac => vec![
            "launchctl".into(),
            "bootstrap".into(),
            mac_domain(env),
            plist(env, service.unit).to_string_lossy().into_owned(),
        ],
        _ => vec![
            "systemctl".into(),
            "--user".into(),
            "restart".into(),
            service.unit.into(),
        ],
    }
}

pub(super) fn restart(
    env: &Env,
    machine: &dyn Machine,
    found: &[Found],
    id: &str,
    even_if_busy: bool,
) -> OpResult {
    let reloads = id == "host" && reloads_by_hand(env, machine, found);
    let Some(service) = found.iter().find(|f| f.id == id) else {
        if reloads {
            if let Some(why) = busy_refusal(env, even_if_busy) {
                return result(id, Outcome::Skipped, why);
            }
            machine.restart_host();
            return result(id, Outcome::Scheduled, "");
        }
        let why = if id == "host" {
            BY_HAND
        } else {
            "that service is not installed on this computer"
        };
        return result(id, Outcome::Skipped, why);
    };
    let why = why_not(env, found, service, reloads);
    if !why.is_empty() {
        return result(id, Outcome::Skipped, why);
    }
    if id == "host" {
        if let Some(why) = busy_refusal(env, even_if_busy) {
            return result(id, Outcome::Skipped, why);
        }
        machine.restart_host();
        return result(id, Outcome::Scheduled, "");
    }
    let argv = restart_argv(env, service);
    // HQ may be reaching this computer through the very service it restarts, or running in it.
    machine.later(argv);
    result(id, Outcome::Scheduled, "")
}
