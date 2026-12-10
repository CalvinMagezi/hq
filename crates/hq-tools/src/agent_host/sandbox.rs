//! The sandbox request HQ sends with every launch on a built-in host.

use hq_core::config::{AgentHostConfig, SandboxMode, SandboxProfile};
use serde_json::{Value, json};

/// The API host Claude Code needs to work at all.
const ANTHROPIC_API_HOST: &str = "api.anthropic.com";
const HTTPS_PORT: u16 = 443;
/// Names a client uses for its own machine when it goes through the proxy.
const LOOPBACK_NAMES: &[&str] = &["127.0.0.1", "::1", "localhost"];

/// `name` or `name:port` from an allow list entry. A bare name means 443.
fn split_entry(entry: &str) -> Option<(String, u16)> {
    let entry = entry.trim();
    if entry.is_empty() {
        return None;
    }
    match entry.rsplit_once(':') {
        Some((host, port)) => Some((host.to_string(), port.parse().ok()?)),
        None => Some((entry.to_string(), HTTPS_PORT)),
    }
}

/// The host and port of the HQ MCP endpoint. It is an address the operator
/// chose, often on a tailnet, so its rule may resolve to a private address.
fn mcp_target(url: &str) -> Option<(String, u16)> {
    let parsed = url::Url::parse(url).ok()?;
    Some((
        parsed.host_str()?.to_string(),
        parsed.port_or_known_default()?,
    ))
}

const SECS_PER_HOUR: u64 = 3600;

/// Seconds of idleness after which the host stops a session; None when off.
pub(super) fn idle_ttl_secs(cfg: &AgentHostConfig) -> Option<u64> {
    (cfg.idle_reap_hours > 0).then(|| cfg.idle_reap_hours.saturating_mul(SECS_PER_HOUR))
}

pub(super) fn plan(cfg: &AgentHostConfig) -> Value {
    let sandbox = &cfg.sandbox;
    if sandbox.mode == SandboxMode::None {
        return json!({ "mode": "none" });
    }
    let mut allow = vec![json!({ "host": ANTHROPIC_API_HOST, "ports": [HTTPS_PORT] })];
    if let Some((host, port)) = cfg.agent_mcp_url.as_deref().and_then(mcp_target) {
        allow.push(json!({ "host": host, "ports": [port], "private": true }));
    }
    let ports = loopback_ports(&sandbox.loopback_ports);
    // Clients that honour HTTP_PROXY send loopback requests to the proxy, which
    // refuses local addresses unless a rule names them as private. They go
    // before `allow_domains` because the proxy takes the first rule that matches.
    if !ports.is_empty() {
        allow.extend(
            LOOPBACK_NAMES
                .iter()
                .map(|host| json!({ "host": host, "ports": ports, "private": true })),
        );
    }
    for entry in &sandbox.allow_domains {
        if entry.trim_start().starts_with("*.") {
            tracing::warn!(entry = %entry, "a wildcard in agent_host.sandbox.allow_domains also allows other sites that share the CDN address; prefer exact hostnames");
        }
        match split_entry(entry) {
            Some((host, port)) => allow.push(json!({ "host": host, "ports": [port] })),
            None => {
                tracing::warn!(entry = %entry, "ignoring a malformed agent_host.sandbox.allow_domains entry")
            }
        }
    }
    // The strict policy's own settings go along under either profile: a host that
    // predates profiles ignores the two new keys and applies the strict policy, and
    // needs the allowlist for the agent to reach its model at all.
    json!({
        "mode": "process",
        "profile": match sandbox.profile {
            SandboxProfile::Open => "open",
            SandboxProfile::Strict => "strict",
        },
        "hide_credentials": sandbox.hide_credentials,
        "allow": allow,
        "writable": sandbox.writable,
        "readable": sandbox.readable,
        "agent_readable": sandbox.agent_readable,
        "loopback_ports": ports,
    })
}

/// `plan` with a session's grants added: more writable and readable paths, loopback ports and
/// proxy rules. A plan with no sandbox (`mode: none`) is returned as it was, and nothing is ever
/// removed, so a grant can only widen what the owner's config already allows.
pub(super) fn extend_plan(
    mut plan: Value,
    grants: &hq_core::grants::SandboxDelta,
    kind: &str,
) -> Value {
    if grants.is_empty() || plan.get("mode").and_then(Value::as_str) == Some("none") {
        return plan;
    }
    let Some(obj) = plan.as_object_mut() else {
        return plan;
    };
    let paths = |list: &[std::path::PathBuf]| -> Vec<Value> {
        list.iter()
            .map(|p| Value::String(p.to_string_lossy().into_owned()))
            .collect()
    };
    for (key, add) in [
        ("writable", paths(&grants.writable)),
        ("readable", paths(&grants.readable)),
        (
            "loopback_ports",
            grants.loopback_ports.iter().map(|p| json!(p)).collect(),
        ),
    ] {
        let list = obj.entry(key).or_insert_with(|| json!([]));
        if let Some(list) = list.as_array_mut() {
            for v in add {
                if !list.contains(&v) {
                    list.push(v);
                }
            }
        }
    }
    // A saved login the owner revealed to this session: read-only, to this agent's kind alone, in
    // the one place the host reads for it. The host reveals only a folder it already hides, and
    // never HQ's own directory.
    if !grants.reveal.is_empty() {
        let table = obj.entry("agent_readable").or_insert_with(|| json!({}));
        if let Some(table) = table.as_object_mut() {
            let mine = table.entry(kind.to_string()).or_insert_with(|| json!([]));
            if let Some(list) = mine.as_array_mut() {
                for v in paths(&grants.reveal) {
                    if !list.contains(&v) {
                        list.push(v);
                    }
                }
            }
        }
    }
    if grants.loopback_ephemeral {
        // Seatbelt cannot allow a port range, so the sandbox opens every local port and closes
        // the protected ones; the owner's own list is kept.
        let mut closed: Vec<u16> = obj
            .get("loopback_except")
            .and_then(Value::as_array)
            .map(|l| {
                l.iter()
                    .filter_map(|p| p.as_u64().map(|p| p as u16))
                    .collect()
            })
            .unwrap_or_default();
        for port in hq_core::grants::PROTECTED_LOCAL_PORTS {
            if !closed.contains(port) {
                closed.push(*port);
            }
        }
        obj.insert("loopback_except".into(), json!(closed));
    }
    let allow = obj.entry("allow").or_insert_with(|| json!([]));
    if let Some(list) = allow.as_array_mut() {
        // A client that picks a random local port (a test runner talking to its own listener)
        // reaches it through the proxy; only the ephemeral range is opened, so HQ's own ports, adb
        // and the databases that sit below it stay closed.
        if grants.loopback_ephemeral {
            let (lo, hi) = hq_core::grants::EPHEMERAL_RANGE;
            for host in LOOPBACK_NAMES {
                let rule = json!({ "host": host, "port_ranges": [[lo, hi]], "private": true });
                if !list.contains(&rule) {
                    list.push(rule);
                }
            }
        }
        // A client that honours HTTP_PROXY reaches a local port through the proxy, which refuses
        // local addresses unless a rule names them as private (as `plan` does for config ports).
        if !grants.loopback_ports.is_empty() {
            for host in LOOPBACK_NAMES {
                let rule = json!({ "host": host, "ports": grants.loopback_ports, "private": true });
                if !list.contains(&rule) {
                    list.push(rule);
                }
            }
        }
        for (host, port) in &grants.allow {
            let rule = json!({ "host": host, "ports": [port] });
            if !list.contains(&rule) {
                list.push(rule);
            }
        }
    }
    plan
}

/// `plan` with the address this launch's session connection really uses allowed, private
/// addresses included. `plan` allows the configured `agent_mcp_url`, but a machine paired through
/// the bridge is given its own forward, and a session connection to a host the allowlist lacks is
/// refused by the egress proxy with a 403 that looks like the server turned the helper away: the
/// helper then has no `sandbox_request` or `report_blocked` to say so. A plan with no sandbox, or
/// an address already allowed on that port, is returned as it was.
pub(super) fn allow_endpoint(mut plan: Value, url: &str) -> Value {
    if plan.get("mode").and_then(Value::as_str) != Some("process") {
        return plan;
    }
    let Some((host, port)) = mcp_target(url) else {
        return plan;
    };
    let Some(obj) = plan.as_object_mut() else {
        return plan;
    };
    let allow = obj.entry("allow").or_insert_with(|| json!([]));
    let Some(list) = allow.as_array_mut() else {
        return plan;
    };
    let covered = list.iter().any(|rule| {
        rule.get("host").and_then(Value::as_str) == Some(host.as_str())
            && rule
                .get("ports")
                .and_then(Value::as_array)
                .is_some_and(|ports| ports.iter().any(|p| p.as_u64() == Some(u64::from(port))))
            && rule.get("private").and_then(Value::as_bool) == Some(true)
    });
    if !covered {
        list.push(json!({ "host": host, "ports": [port], "private": true }));
    }
    plan
}

/// Whether a sandbox request is the strict profile: the one whose files, network and (since the
/// host isolates it) MCP servers are limited.
pub(super) fn is_strict(plan: &Value) -> bool {
    plan.get("mode").and_then(Value::as_str) == Some("process")
        && plan.get("profile").and_then(Value::as_str) != Some("open")
}

/// The plan an owner-approved unsandboxed start gets: the open profile with the credential stores
/// visible. It is not the host's `mode: none`: HQ's own files (the host's tokens, `~/.hq`, the
/// vault's database and config) and other processes' environments stay walled off. A host the
/// owner set to no sandbox at all stays that way.
pub(super) fn unsandboxed_plan(cfg: &AgentHostConfig) -> Value {
    let mut open = cfg.clone();
    open.sandbox.profile = SandboxProfile::Open;
    open.sandbox.hide_credentials = false;
    plan(&open)
}

/// The plan an owner-approved start with no sandbox at all gets. Everything is readable, HQ's own
/// tokens and the vault database included; the card says so.
pub(super) fn full_plan() -> Value {
    json!({ "mode": "none" })
}

/// The plan a launch under `strict_paths` gets: the same allowlist, always the strict profile.
pub(super) fn strict_plan(cfg: &AgentHostConfig) -> Value {
    let mut strict = cfg.clone();
    strict.sandbox.mode = SandboxMode::Process;
    strict.sandbox.profile = SandboxProfile::Strict;
    plan(&strict)
}

/// Whether `cwd` lies under one of the configured strict paths. An entry is a path or a glob
/// whose `*` matches inside one path component; everything below a match counts.
pub(super) fn is_strict_path(entries: &[String], cwd: &str) -> bool {
    let cwd = std::path::PathBuf::from(cwd);
    let cwd: Vec<_> = cwd.components().collect();
    entries.iter().any(|entry| {
        let entry = super::expand_home(entry);
        let pat: Vec<_> = entry.components().collect();
        !pat.is_empty()
            && pat.len() <= cwd.len()
            && pat.iter().zip(&cwd).all(|(p, c)| {
                wild_match(
                    &p.as_os_str().to_string_lossy(),
                    &c.as_os_str().to_string_lossy(),
                )
            })
    })
}

fn wild_match(pat: &str, text: &str) -> bool {
    let Some((head, tail)) = pat.split_once('*') else {
        return pat == text;
    };
    let Some(rest) = text.strip_prefix(head) else {
        return false;
    };
    (0..=rest.len()).any(|i| rest.is_char_boundary(i) && wild_match(tail, &rest[i..]))
}

/// The configured loopback ports without port 0 or repeats.
fn loopback_ports(configured: &[u16]) -> Vec<u16> {
    let mut ports: Vec<u16> = configured.iter().copied().filter(|p| *p != 0).collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> AgentHostConfig {
        AgentHostConfig::default()
    }

    /// A change the owner approved through `config_edit` reaches the next launch's plan: `host()`
    /// loads the config file on every call, so nothing needs a restart.
    #[test]
    fn a_profile_changed_from_chat_is_the_next_plans_profile() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, "agent_host:\n  sandbox:\n    profile: strict\n").unwrap();
        let load = || {
            hq_core::config::HqConfig::load_from_path(&path)
                .unwrap()
                .agent_host
        };
        assert_eq!(plan(&load())["profile"], "strict");
        let key = crate::config_edit::key("agent_host.sandbox.profile").unwrap();
        crate::config_edit::write_key(&path, key, &json!("open")).unwrap();
        assert_eq!(plan(&load())["profile"], "open");
        let key = crate::config_edit::key("agent_host.sandbox.mode").unwrap();
        crate::config_edit::write_key(&path, key, &json!("none")).unwrap();
        assert_eq!(plan(&load())["mode"], "none");
    }

    #[test]
    fn grants_only_widen_a_plan_and_leave_an_unsandboxed_one_alone() {
        use hq_core::grants::SandboxDelta;
        let delta = SandboxDelta {
            writable: vec!["/h/.gradle".into()],
            loopback_ports: vec![5037],
            allow: vec![("pub.dev".into(), 443)],
            ..Default::default()
        };
        let base = strict_plan(&cfg());
        let before = base["writable"].as_array().unwrap().len();
        let plan = extend_plan(base.clone(), &delta, "claude");
        assert_eq!(plan["writable"].as_array().unwrap().len(), before + 1);
        assert!(
            plan["writable"]
                .as_array()
                .unwrap()
                .contains(&json!("/h/.gradle"))
        );
        assert!(
            plan["loopback_ports"]
                .as_array()
                .unwrap()
                .contains(&json!(5037))
        );
        assert!(
            plan["allow"]
                .as_array()
                .unwrap()
                .contains(&json!({"host": "pub.dev", "ports": [443]}))
        );
        assert_eq!(
            extend_plan(plan.clone(), &delta, "claude")["writable"],
            plan["writable"],
            "twice adds nothing"
        );
        assert_eq!(
            extend_plan(plan.clone(), &delta, "claude")["allow"],
            plan["allow"],
            "a host granted twice is listed once"
        );
        assert_eq!(
            extend_plan(base.clone(), &SandboxDelta::default(), "claude"),
            base
        );
        let eph = SandboxDelta {
            loopback_ephemeral: true,
            ..Default::default()
        };
        let plan = extend_plan(base.clone(), &eph, "claude");
        assert!(plan["allow"].as_array().unwrap().contains(
            &json!({"host": "127.0.0.1", "port_ranges": [[49152, 65535]], "private": true})
        ));
        assert_eq!(
            extend_plan(plan.clone(), &eph, "claude")["allow"],
            plan["allow"]
        );
        let closed = &plan["loopback_except"];
        assert!(
            closed.as_array().unwrap().contains(&json!(5678))
                && closed.as_array().unwrap().contains(&json!(5037))
        );
        assert_eq!(
            extend_plan(plan.clone(), &eph, "claude")["loopback_except"],
            *closed
        );
        assert!(
            extend_plan(base.clone(), &SandboxDelta::default(), "claude")
                .get("loopback_except")
                .is_none()
        );
        let none = json!({ "mode": "none" });
        assert_eq!(extend_plan(none.clone(), &delta, "claude"), none);
    }

    #[test]
    fn a_working_directory_under_a_strict_path_is_strict() {
        let paths = vec!["/work/clients/*".to_string(), "/secret".to_string()];
        assert!(is_strict_path(&paths, "/work/clients/acme/app"));
        assert!(is_strict_path(&paths, "/secret"));
        assert!(!is_strict_path(&paths, "/work/clients"));
        assert!(!is_strict_path(&paths, "/work/own/app"));
        assert!(!is_strict_path(&paths, "/secretive"));
        assert!(!is_strict_path(&[], "/anything"));
    }

    #[test]
    fn the_wide_unsandboxed_plan_is_open_with_logins_visible_and_the_full_one_is_no_sandbox() {
        let mut c = cfg();
        c.sandbox.profile = SandboxProfile::Strict;
        c.sandbox.hide_credentials = true;
        let wide = unsandboxed_plan(&c);
        assert_eq!(wide["mode"], "process");
        assert_eq!(wide["profile"], "open");
        assert_eq!(wide["hide_credentials"], false);
        // A host the owner left without a sandbox stays that way.
        c.sandbox.mode = SandboxMode::None;
        assert_eq!(unsandboxed_plan(&c), json!({ "mode": "none" }));
        assert_eq!(full_plan(), json!({ "mode": "none" }));
    }

    #[test]
    fn the_strict_plan_is_strict_even_when_the_default_is_open_or_off() {
        let mut c = cfg();
        c.sandbox.mode = SandboxMode::None;
        let p = strict_plan(&c);
        assert_eq!(p["mode"], "process");
        assert_eq!(p["profile"], "strict");
    }

    #[test]
    fn process_is_the_default_and_allows_only_the_api() {
        let p = plan(&cfg());
        assert_eq!(p["mode"], "process");
        assert_eq!(
            p["allow"],
            json!([{ "host": "api.anthropic.com", "ports": [443] }])
        );
    }

    #[test]
    fn the_mcp_endpoint_is_allowed_on_its_own_port_and_may_be_private() {
        let mut c = cfg();
        c.agent_mcp_url = Some("https://hq.example.ts.net:8444/mcp".into());
        let p = plan(&c);
        assert_eq!(
            p["allow"][1],
            json!({ "host": "hq.example.ts.net", "ports": [8444], "private": true })
        );
    }

    #[test]
    fn a_session_endpoint_the_plan_lacks_is_allowed_and_one_it_has_is_not_added_twice() {
        let mut c = cfg();
        c.agent_mcp_url = Some("https://hq.example.ts.net:8444/mcp".into());
        let base = plan(&c);
        // The configured address: nothing to add.
        let same = allow_endpoint(base.clone(), "https://hq.example.ts.net:8444/mcp");
        assert_eq!(same, base);
        // A bridge forward on loopback, which `plan` never heard of.
        let bridged = allow_endpoint(base.clone(), "http://127.0.0.1:47411/mcp");
        let rules = bridged["allow"].as_array().unwrap();
        assert!(rules.contains(&json!({ "host": "127.0.0.1", "ports": [47411], "private": true })));
        assert_eq!(rules.len(), base["allow"].as_array().unwrap().len() + 1);
        assert_eq!(
            allow_endpoint(bridged.clone(), "http://127.0.0.1:47411/mcp"),
            bridged
        );
        // The same host on another port is another rule.
        let other = allow_endpoint(base, "https://hq.example.ts.net:9000/mcp");
        assert!(
            other["allow"].as_array().unwrap().contains(
                &json!({ "host": "hq.example.ts.net", "ports": [9000], "private": true })
            )
        );
    }

    #[test]
    fn a_host_with_no_sandbox_is_left_alone_and_a_bad_url_adds_nothing() {
        let none = json!({ "mode": "none" });
        assert_eq!(allow_endpoint(none.clone(), "http://127.0.0.1:1/mcp"), none);
        let base = plan(&cfg());
        assert_eq!(allow_endpoint(base.clone(), "not a url"), base);
    }

    #[test]
    fn only_a_process_plan_that_is_not_open_is_strict() {
        assert!(is_strict(&strict_plan(&cfg())));
        assert!(!is_strict(&plan(&cfg())));
        assert!(!is_strict(&full_plan()));
        assert!(!is_strict(&unsandboxed_plan(&cfg())));
    }

    #[test]
    fn extra_domains_take_an_optional_port_and_bad_entries_are_dropped() {
        let mut c = cfg();
        c.sandbox.allow_domains = vec![
            "github.com".into(),
            "*.npmjs.org:443".into(),
            "x:notaport".into(),
            " ".into(),
            "dev.test:8080".into(),
        ];
        let p = plan(&c);
        let hosts: Vec<&str> = p["allow"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["host"].as_str().unwrap())
            .collect();
        assert_eq!(
            hosts,
            ["api.anthropic.com", "github.com", "*.npmjs.org", "dev.test"]
        );
        assert_eq!(p["allow"][3]["ports"], json!([8080]));
        assert!(
            p["allow"][1].get("private").is_none(),
            "extra domains never get a private address"
        );
    }

    #[test]
    fn loopback_ports_are_sent_and_reachable_through_the_proxy_as_private_loopback_names() {
        let mut c = cfg();
        c.sandbox.loopback_ports = vec![11434, 0, 5037, 11434];
        let p = plan(&c);
        assert_eq!(
            p["loopback_ports"],
            json!([5037, 11434]),
            "port 0 and repeats are dropped"
        );
        let allow = p["allow"].as_array().unwrap();
        assert_eq!(
            allow[1],
            json!({ "host": "127.0.0.1", "ports": [5037, 11434], "private": true })
        );
        assert_eq!(
            allow[2],
            json!({ "host": "::1", "ports": [5037, 11434], "private": true })
        );
        assert_eq!(
            allow[3],
            json!({ "host": "localhost", "ports": [5037, 11434], "private": true })
        );
        assert_eq!(allow.len(), 4);
    }

    #[test]
    fn loopback_rules_come_before_a_plain_domain_entry_for_the_same_name() {
        let mut c = cfg();
        c.sandbox.allow_domains = vec!["localhost:11434".into()];
        c.sandbox.loopback_ports = vec![11434];
        let p = plan(&c);
        let first_localhost = p["allow"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["host"] == "localhost")
            .unwrap();
        assert_eq!(
            first_localhost["private"], true,
            "the proxy takes the first match"
        );
    }

    #[test]
    fn no_loopback_ports_adds_no_private_rule() {
        let p = plan(&cfg());
        assert_eq!(p["loopback_ports"], json!([]));
        assert!(
            p["allow"]
                .as_array()
                .unwrap()
                .iter()
                .all(|a| a.get("private").is_none())
        );
    }

    #[test]
    fn agent_readable_paths_are_passed_through_by_agent() {
        let mut c = cfg();
        c.sandbox
            .agent_readable
            .insert("claude".into(), vec!["/home/alice/.config/gh".into()]);
        let p = plan(&c);
        assert_eq!(
            p["agent_readable"],
            json!({ "claude": ["/home/alice/.config/gh"] })
        );
    }

    #[test]
    fn idle_reaping_defaults_to_a_day_and_zero_turns_it_off() {
        let mut c = cfg();
        assert_eq!(idle_ttl_secs(&c), Some(24 * 3600));
        c.idle_reap_hours = 0;
        assert_eq!(idle_ttl_secs(&c), None);
    }

    #[test]
    fn the_open_profile_is_sent_by_default_with_the_strict_settings_beside_it() {
        let p = plan(&cfg());
        assert_eq!(p["profile"], "open");
        assert_eq!(p["hide_credentials"], true);
        // A host that predates profiles ignores both keys and applies the strict
        // policy, which cannot reach the model without this entry.
        assert_eq!(
            p["allow"],
            json!([{ "host": "api.anthropic.com", "ports": [443] }])
        );
    }

    #[test]
    fn a_strict_profile_and_shared_credentials_are_sent_as_configured() {
        let mut c = cfg();
        c.sandbox.profile = SandboxProfile::Strict;
        c.sandbox.hide_credentials = false;
        let p = plan(&c);
        assert_eq!(p["profile"], "strict");
        assert_eq!(p["hide_credentials"], false);
    }

    #[test]
    fn mode_none_sends_no_policy() {
        let mut c = cfg();
        c.sandbox.mode = SandboxMode::None;
        assert_eq!(plan(&c), json!({ "mode": "none" }));
    }

    #[test]
    fn a_revealed_login_goes_to_this_agents_kind_read_only_and_nothing_else_changes() {
        let mut c = cfg();
        c.sandbox
            .agent_readable
            .insert("claude".into(), vec!["/home/u/.config/gh".into()]);
        let base = plan(&c);
        use hq_core::grants::SandboxDelta;
        let delta = SandboxDelta {
            reveal: vec!["/home/u/.azure".into()],
            ..Default::default()
        };
        let got = extend_plan(base.clone(), &delta, "claude");
        assert_eq!(
            got["agent_readable"]["claude"],
            json!(["/home/u/.config/gh", "/home/u/.azure"]),
            "the owner's own entries are kept"
        );
        assert_eq!(
            got["readable"], base["readable"],
            "never added to the read list"
        );
        assert_eq!(got["writable"], base["writable"]);
        let other = extend_plan(base.clone(), &delta, "codex");
        assert_eq!(other["agent_readable"]["codex"], json!(["/home/u/.azure"]));
        assert_eq!(
            extend_plan(got.clone(), &delta, "claude"),
            got,
            "applying twice adds nothing"
        );
    }
}
