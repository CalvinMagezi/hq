//! Every way a helper starts, held to the brain's subscription.
//!
//! The brain here is the owner's real shape: a Copilot-served Gemini model on the generic
//! `openai-compatible` kind. One test per entry point of `tests/spawn_choke_point.rs`'s list
//! (that test names each file below, so a new start path has to be added here too).
//!
//! Paths covered, by the file that starts the helper:
//! * `harness_session/launch.rs` `launch_session` (resume, stack jobs) and `spawn_on_as`
//! * `harness_session/tools/spawn.rs` (chat, MCP, `harness: auto`) through `choose.rs` lanes
//! * `harness_session/review_run.rs` (verification reviews) through `lanes_for` and `HelperReviewer`
//! * `harness_session/tools/spawn.rs` review start (`_hq_review_of`) through `resolve_auto_with`
//! * `harness_session/failover.rs`, `handover/live.rs` through `lanes_for_with`
//! * `harness_session/handoff.rs`, `a2a.rs` (`agent_delegate`) through `spawn_on`
//! * `harness_session/quota_gate.rs` fallback chains, `harness_session/lane_walk.rs`
//! * `harness_session/stack.rs` through `launch_session`

use std::sync::Arc;

use hq_core::config::HqConfig;
use hq_db::Database;

use super::brain_guard::tests::{WithConfig, copilot_served_brain};
use super::choose::{Context, lanes_for, resolve_auto, resolve_auto_with};
use super::tests::{CREATED, OK, calls, fake_host, harness, launch, spawn_req};
use super::*;
use crate::agent_host::scripted::ScriptedHost;

const NAMES: [&str; 3] = ["github-copilot", "copilot", "copilot-lean"];

fn no_host() -> ScriptedHost {
    ScriptedHost::new(std::path::PathBuf::from("/nonexistent")).without_binary_preflight()
}

fn is_refused(err: &anyhow::Error) -> bool {
    super::brain_guard::is_refusal(err)
}

#[tokio::test]
async fn launch_session_refuses_a_copilot_helper_before_the_host_is_touched() {
    let _cfg = WithConfig::new(copilot_served_brain());
    for name in ["github-copilot", "copilot-lean"] {
        let (dir, host) = fake_host(&[
            ("workspace create", CREATED.into(), None),
            ("agent start", OK.into(), None),
        ]);
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = HqConfig::default();
        cfg.agent_host.harness_profiles.insert(
            "copilot-lean".into(),
            hq_core::config::HarnessProfileConfig {
                base: "github-copilot".into(),
                ..Default::default()
            },
        );
        let h = resolve_in(&cfg.agent_host, name).unwrap();
        let err = launch::launch_session(&db, &h, launch(host, "hs-bg1", Some("go")))
            .await
            .unwrap_err();
        assert!(is_refused(&err), "{name}: {err:#}");
        assert_eq!(calls(&dir), "", "{name}: the host was called");
    }
}

#[tokio::test]
async fn a_resume_goes_through_the_same_stop() {
    // `control::resume` ends in `launch_session` with `resuming: true`.
    let _cfg = WithConfig::new(copilot_served_brain());
    let (dir, host) = fake_host(&[("agent start", OK.into(), None)]);
    let db = Arc::new(Database::open_memory().unwrap());
    let mut l = launch(host, "hs-bg2", Some("carry on"));
    l.resuming = true;
    let err = launch::launch_session(&db, &harness("github-copilot"), l)
        .await
        .unwrap_err();
    assert!(is_refused(&err), "{err:#}");
    assert_eq!(calls(&dir), "");
}

#[tokio::test]
async fn spawn_on_refuses_before_it_makes_a_worktree_or_takes_a_slot() {
    // Handoff, handover, delegation, review runs, failover and the spawn tool all call this.
    let _cfg = WithConfig::new(copilot_served_brain());
    for purpose in [Purpose::Code, Purpose::Review, Purpose::Research] {
        let (dir, host) = fake_host(&[("worktree add", OK.into(), None)]);
        let db = Arc::new(Database::open_memory().unwrap());
        let req = launch::SpawnRequest {
            worktree: Some(crate::agent_host::WorktreeBase::Branch {
                name: "feature".into(),
                from: None,
            }),
            ..spawn_req("github-copilot", Some(purpose), None, &[])
        };
        let err = spawn_on(&db, Arc::new(host), req).await.unwrap_err();
        assert!(is_refused(&err), "{}: {err:#}", purpose.as_str());
        assert_eq!(calls(&dir), "", "{}: a worktree was made", purpose.as_str());
    }
}

#[test]
fn routing_never_offers_the_lane_for_any_purpose_with_the_cap_on() {
    // Chat and MCP `auto`, the pipeline's review start, the verification reviewer, failover and
    // handover all read the lanes from here.
    let cfg = copilot_served_brain();
    let db = Arc::new(Database::open_memory().unwrap());
    let host = no_host();
    for purpose in [
        Purpose::Code,
        Purpose::Review,
        Purpose::Research,
        Purpose::General,
        Purpose::Monitor,
    ] {
        for lane in lanes_for(&db, &cfg, &host, purpose, None) {
            let copilot = NAMES.contains(&lane.name.as_str());
            assert_eq!(
                lane.unusable
                    .as_deref()
                    .is_some_and(|w| w.contains("hard cap")),
                copilot,
                "{} for {}: {:?}",
                lane.name,
                purpose.as_str(),
                lane.unusable
            );
        }
        let picked = resolve_auto(&db, &cfg, &host, Some(purpose), &[], None);
        if let Ok(c) = picked {
            assert!(!NAMES.contains(&c.harness.as_str()), "{c:?}");
            assert!(c.then.iter().all(|l| !NAMES.contains(&l.as_str())), "{c:?}");
        }
    }
}

#[test]
fn the_pipelines_review_start_cannot_choose_it_even_when_it_is_the_best_fit() {
    // `tools/spawn.rs::choose_for` routes a review of a builder's diff with `resolve_auto_with`
    // and the diff's profile; strengths the owner wrote for the lane do not lift the cap.
    let mut cfg = copilot_served_brain();
    cfg.agent_host.routing.review = vec!["github-copilot".into(), "codex".into()];
    cfg.agent_host.harness_profiles.insert(
        "github-copilot".into(),
        hq_core::config::HarnessProfileConfig {
            base: "github-copilot".into(),
            strengths: vec!["rust".into()],
            ..Default::default()
        },
    );
    let db = Arc::new(Database::open_memory().unwrap());
    let profile = super::review_profile::from_numstat("40\t0\ta.rs\n");
    let ctx = Context::load(&db, Purpose::Review).for_review_of(profile);
    let c = resolve_auto_with(
        &db,
        &cfg,
        &no_host(),
        Some(Purpose::Review),
        &["claude-code".to_string()],
        None,
        &ctx,
    )
    .unwrap();
    assert_eq!(c.harness, "codex", "{c:?}");
}

#[test]
fn the_verification_reviewer_never_lists_it_as_a_lane() {
    let cfg = copilot_served_brain();
    let db = Arc::new(Database::open_memory().unwrap());
    let lanes = lanes_for(&db, &cfg, &no_host(), Purpose::Review, None);
    let reviewer = crate::tasks::verify::HelperReviewer::new(
        Ok(lanes),
        Arc::new(NoRun),
        std::time::Duration::from_secs(1),
    );
    use crate::tasks::verify::reviewer::Reviewer;
    let models = reviewer.models();
    assert!(!models.is_empty(), "other lanes stay open");
    assert!(
        models.iter().all(|m| !NAMES.contains(&m.as_str())),
        "{models:?}"
    );
    // Not even as a lane that is only out of quota for now: the pool is what waits and retries.
    assert!(
        reviewer
            .lane_pool()
            .iter()
            .all(|m| !NAMES.contains(&m.as_str())),
        "{:?}",
        reviewer.lane_pool()
    );
}

struct NoRun;

#[async_trait::async_trait]
impl crate::tasks::verify::helper_reviewer::Runner for NoRun {
    async fn run(
        &self,
        _lane: &str,
        _prompt: &str,
        _timeout: std::time::Duration,
    ) -> anyhow::Result<review_run::Ran> {
        anyhow::bail!("no review runs in this test")
    }
}

#[test]
fn a_quota_fallback_chain_drops_the_lane_but_keeps_the_one_asked_for() {
    let mut cfg = copilot_served_brain();
    cfg.agent_host.harness_profiles.insert(
        "claude-total".into(),
        hq_core::config::HarnessProfileConfig {
            base: "claude-code".into(),
            fallback: vec!["copilot-lean".into(), "codex".into()],
            ..Default::default()
        },
    );
    let db = Database::open_memory().unwrap();
    let now = chrono::Utc::now();
    let plan = quota_gate::Plan::with_extra(
        &db,
        &cfg,
        "laptop",
        "claude-total",
        now,
        &["github-copilot".to_string(), "cursor".to_string()],
    );
    assert_eq!(plan.chain, ["claude-total", "codex", "cursor"]);
    // Asked for by name, the lane stays first so its refusal is the answer.
    let named = quota_gate::Plan::with_extra(&db, &cfg, "laptop", "github-copilot", now, &[]);
    assert_eq!(named.chain, ["github-copilot"]);
}

#[tokio::test]
async fn a_refusal_in_a_lane_walk_passes_the_lane_over_and_does_not_rest_it() {
    let _cfg = WithConfig::new(copilot_served_brain());
    let db = Database::open_memory().unwrap();
    let lanes = ["github-copilot", "codex"].map(str::to_string);
    let walk = lane_walk::fall_through(&db, "laptop", true, lanes, |lane| async move {
        let h = harness(&lane);
        match super::brain_guard::refuse(&super::brain_guard::current_config(), &h.name) {
            Err(e) => lane_walk::Try::Failed(e),
            Ok(()) => lane_walk::Try::Started(serde_json::Value::Null),
        }
    })
    .await;
    assert_eq!(walk.started.map(|(l, _)| l).as_deref(), Some("codex"));
    assert_eq!(walk.passed_over.len(), 1);
    assert!(walk.stopped.is_none());
    let now = chrono::Utc::now().timestamp();
    assert!(
        hq_db::lane_health::active_for(&db, "laptop", "github-copilot", now)
            .unwrap()
            .is_none(),
        "a refusal says nothing about the lane's health"
    );
}

#[test]
fn switching_the_brain_away_from_copilot_releases_the_lane_at_once() {
    let mut cfg = copilot_served_brain();
    cfg.backends.primary = "router".into();
    cfg.backends.background = String::new();
    let db = Arc::new(Database::open_memory().unwrap());
    let lanes = lanes_for(&db, &cfg, &no_host(), Purpose::Code, None);
    assert!(lanes.iter().all(|l| {
        l.unusable
            .as_deref()
            .is_none_or(|w| !w.contains("hard cap"))
    }));
    assert!(super::brain_guard::refuse(&cfg, "github-copilot").is_ok());
}
