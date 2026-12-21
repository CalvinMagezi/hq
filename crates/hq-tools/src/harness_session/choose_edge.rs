//! `harness: "auto"` for code work, with HQ's own `hq-edge` as the last stop.
//!
//! The order is the one in `choose`: the owner's routing list over the computer asked about, so a
//! healthy, signed-in, under-quota coding lane on a paired computer always wins. Only when that
//! finds nothing, because the computer does not answer or every one of its coding lanes is
//! resting in `lane_health`, over its live cap or past its quota line, does the pick fall back to
//! `hq-edge` on host `local`, and only when the work targets a GitHub repository HQ may publish
//! to. Otherwise the start is refused with what to fix. The reason is plain code over the config,
//! the registry and the stored readings; no model chooses, and the reply's `chosen` says it.

use std::sync::Arc;

use anyhow::{Result, bail};
use hq_core::config::HqConfig;
use hq_db::Database;

use super::Purpose;
use super::choose::{Choice, lanes_for, resolve_auto_for};
use super::edge::{HARNESS as EDGE, HOST as EDGE_HOST};
use super::weight::Work;
use crate::agent_host::HostBackend;

/// What the fallback needs to know about the work. Built by the caller from the start's
/// arguments and the owner's GitHub settings.
#[derive(Debug, Clone, Default)]
pub struct EdgeTarget {
    /// Whether this process can run `hq-edge` at all.
    pub available: bool,
    /// The GitHub repository (`owner/name`) the work targets, when it names one.
    pub repo: Option<String>,
    /// The repositories HQ may publish to (`github_write`).
    pub allowed: Vec<String>,
}

/// Whether `host` answers. A host that errors in any other way did answer.
pub fn host_up(host: &dyn HostBackend) -> bool {
    !matches!(host.version(), Err(e) if e.is_unreachable())
}

/// The pick for `hq-edge`, or the reason it cannot take this work. `why` is what stopped every
/// computer's lane; `skipped` is each lane's own reason.
pub fn fallback(
    db: &Database,
    why: &str,
    skipped: Vec<(String, String)>,
    t: &EdgeTarget,
) -> Result<Choice> {
    if !t.available {
        bail!(
            "no coding agent can take this right now ({why}), and hq-edge is not installed in this process. Name an agent with harness, or fix the first lane."
        );
    }
    let Some(repo) = t.repo.as_deref() else {
        bail!(
            "no coding agent can take this right now ({why}). hq-edge could stand in, but it only works on a GitHub repository: pass `repo` (owner/name) or name the repository in the task. Otherwise bring a computer back or wait for a lane to stop resting."
        );
    };
    if !t.allowed.iter().any(|r| r.eq_ignore_ascii_case(repo)) {
        bail!(
            "no coding agent can take this right now ({why}). hq-edge cannot stand in for {repo}: HQ has no write access to it. The owner can allow it from their phone (config_edit, key github_write.repos, a card) or pick it for HQ's GitHub App, or bring a computer back."
        );
    }
    let now = chrono::Utc::now().timestamp();
    if let Some(c) = hq_db::lane_health::active_for(db, EDGE_HOST, EDGE, now)? {
        bail!(
            "no coding agent can take this right now ({why}), and hq-edge is resting ({}: {})",
            c.kind,
            c.reason
        );
    }
    Ok(Choice {
        harness: EDGE.to_string(),
        reason: format!("fell back to hq-edge on host {EDGE_HOST} for {repo}: {why}"),
        skipped,
        then: Vec::new(),
        fallback: Some(why.to_string()),
    })
}

/// [`resolve_auto_for`] with the fallback. `host_up` is whether `host` answered (see [`host_up`]).
/// Work that is not code never falls back.
pub fn route(
    db: &Arc<Database>,
    cfg: &HqConfig,
    host: &dyn HostBackend,
    host_up: bool,
    purpose: Option<Purpose>,
    avoid: &[String],
    t: &EdgeTarget,
) -> Result<Choice> {
    route_for(db, cfg, host, host_up, purpose, avoid, t, &Work::standard())
}

/// [`route`] for work of a known weight (`weight::assess`).
#[allow(clippy::too_many_arguments)]
pub fn route_for(
    db: &Arc<Database>,
    cfg: &HqConfig,
    host: &dyn HostBackend,
    host_up: bool,
    purpose: Option<Purpose>,
    avoid: &[String],
    t: &EdgeTarget,
    work: &Work,
) -> Result<Choice> {
    let resolve = || resolve_auto_for(db, cfg, host, purpose, avoid, None, work);
    if purpose.unwrap_or(Purpose::Code) != Purpose::Code {
        return resolve();
    }
    if !host_up {
        return fallback(
            db,
            &format!("host {} is unreachable", host.name()),
            Vec::new(),
            t,
        );
    }
    match resolve() {
        Ok(choice) => Ok(choice),
        Err(first) => {
            let skipped: Vec<(String, String)> = lanes_for(db, cfg, host, Purpose::Code, None)
                .into_iter()
                .filter_map(|l| l.unusable.map(|why| (l.name, why)))
                .collect();
            let why = format!(
                "every coding lane on {} is resting, over quota or unavailable",
                host.name()
            );
            fallback(db, &why, skipped, t).map_err(|refusal| {
                // Keep the router's own list of what each lane lacked next to the refusal.
                anyhow::anyhow!("{refusal:#} ({first:#})")
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_host::scripted::ScriptedHost;
    use hq_db::lane_health::{KIND_QUOTA, record_cooldown};

    const REPO: &str = "example/app";

    fn host() -> ScriptedHost {
        ScriptedHost::new(std::path::PathBuf::from("/nonexistent")).without_binary_preflight()
    }

    fn target(repo: Option<&str>, allowed: &[&str]) -> EdgeTarget {
        EdgeTarget {
            available: true,
            repo: repo.map(str::to_string),
            allowed: allowed.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn two_lanes() -> HqConfig {
        let mut cfg = HqConfig::default();
        cfg.agent_host.routing.code = vec!["claude-code".into(), "codex".into()];
        cfg
    }

    fn cool(db: &Database, lane: &str) {
        record_cooldown(
            db,
            "local",
            lane,
            KIND_QUOTA,
            "it ran into a usage limit",
            None,
            chrono::Utc::now().timestamp(),
        )
        .unwrap();
    }

    #[test]
    fn a_healthy_paired_lane_is_preferred_over_hq_edge() {
        let db = Arc::new(Database::open_memory().unwrap());
        let t = target(Some(REPO), &[REPO]);
        let c = route(
            &db,
            &two_lanes(),
            &host(),
            true,
            Some(Purpose::Code),
            &[],
            &t,
        )
        .unwrap();
        assert_eq!(c.harness, "claude-code", "{c:?}");
        assert!(c.fallback.is_none());
        assert_eq!(c.to_json()["by"], "routing");
        // One lane resting still leaves the next lane ahead of the edge.
        cool(&db, "claude-code");
        let c = route(&db, &two_lanes(), &host(), true, None, &[], &t).unwrap();
        assert_eq!(c.harness, "codex", "{c:?}");
    }

    #[test]
    fn an_unreachable_host_falls_back_to_hq_edge_and_says_why() {
        let db = Arc::new(Database::open_memory().unwrap());
        let t = target(Some(REPO), &["Example/App"]);
        let c = route(&db, &two_lanes(), &host(), false, None, &[], &t).unwrap();
        assert_eq!(c.harness, "hq-edge");
        let j = c.to_json();
        assert_eq!(j["by"], "fallback");
        assert!(
            j["fallback_reason"]
                .as_str()
                .unwrap()
                .contains("unreachable"),
            "{j}"
        );
        assert!(
            c.reason.contains(REPO) && c.reason.contains("local"),
            "{}",
            c.reason
        );
    }

    #[test]
    fn every_lane_resting_or_over_its_cap_falls_back_to_hq_edge() {
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = two_lanes();
        cool(&db, "claude-code");
        // codex sits at its live cap of one with a session already running.
        cfg.agent_host
            .spawn_limits
            .max_live_per_harness
            .insert("codex".into(), 1);
        db.with_conn(|c| {
            hq_db::harness_sessions_registry::insert(
                c,
                &hq_db::harness_sessions_registry::NewSession {
                    id: "hs-c0",
                    harness: "codex",
                    label: "hs-c0",
                    cwd: "/w",
                    mission_id: None,
                    placement: hq_db::harness_sessions_registry::Placement {
                        host: "local",
                        agent_name: "hs-c0",
                        workspace_id: "w1",
                        pane_id: "w1:p1",
                    },
                    purpose: None,
                },
            )
        })
        .unwrap();
        let t = target(Some(REPO), &[REPO]);
        let c = route(&db, &cfg, &host(), true, Some(Purpose::Code), &[], &t).unwrap();
        assert_eq!(c.harness, "hq-edge", "{c:?}");
        let why = c.fallback.as_deref().unwrap();
        assert!(
            why.contains("resting") && why.contains("over quota"),
            "{why}"
        );
        let skipped: Vec<&str> = c.skipped.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(skipped, ["claude-code", "codex"]);
    }

    #[test]
    fn without_a_writeable_github_repo_the_fallback_refuses_with_what_to_do() {
        let db = Arc::new(Database::open_memory().unwrap());
        let cfg = two_lanes();
        // No repository named.
        let e = route(&db, &cfg, &host(), false, None, &[], &target(None, &[REPO]))
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("GitHub repository") && e.contains("`repo`"),
            "{e}"
        );
        // A repository HQ cannot write to.
        let e = route(
            &db,
            &cfg,
            &host(),
            false,
            None,
            &[],
            &target(Some("other/thing"), &[REPO]),
        )
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("other/thing") && e.contains("github_write.repos"),
            "{e}"
        );
        // hq-edge not installed in this process.
        let off = EdgeTarget {
            available: false,
            ..target(Some(REPO), &[REPO])
        };
        assert!(route(&db, &cfg, &host(), false, None, &[], &off).is_err());
        // The same refusal when the lanes are resting rather than the computer gone.
        cool(&db, "claude-code");
        cool(&db, "codex");
        let e = route(&db, &cfg, &host(), true, None, &[], &target(None, &[]))
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("GitHub repository") && e.contains("resting"),
            "{e}"
        );
    }

    #[test]
    fn a_resting_edge_and_non_code_work_never_fall_back() {
        let db = Arc::new(Database::open_memory().unwrap());
        let cfg = two_lanes();
        let t = target(Some(REPO), &[REPO]);
        cool(&db, "hq-edge");
        let e = route(&db, &cfg, &host(), false, None, &[], &t).unwrap_err();
        assert!(e.to_string().contains("hq-edge is resting"), "{e}");
        // A research start on a computer that does not answer is the router's business, not the edge's.
        let db = Arc::new(Database::open_memory().unwrap());
        let c = route(&db, &cfg, &host(), false, Some(Purpose::Research), &[], &t);
        assert!(c.map_or(true, |c| c.harness != "hq-edge"));
    }
}
