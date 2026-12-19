//! The chooser's second pass: the weight of the work, lane ceilings, the shorter reliability
//! window and the trial run for a demoted lane. Plain code over lanes and a context, so each rule
//! is one small case.

use std::sync::Arc;

use hq_core::config::{HarnessProfileConfig, HqConfig};
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;

use super::Purpose;
use super::choose::{
    Context, Lane, PROBATION_AFTER_SECS, ROUTING_WINDOW_DAYS, pick_with, resolve_auto_for,
};
use super::weight::{Weight, Work};
use crate::agent_host::scripted::ScriptedHost;

fn lane(name: &str) -> Lane {
    Lane {
        name: name.into(),
        running: 0,
        unusable: None,
        pressure: None,
        unreliable: None,
        silent: false,
        verified: false,
        remaining_pct: None,
        expiring_pct: None,
        stack_affinity: 0,
        review_score: 0,
        reserved: None,
        metered: false,
    }
}

fn names(items: &[&str]) -> Vec<Lane> {
    items.iter().map(|n| lane(n)).collect()
}

fn work(weight: Weight) -> Work {
    Work {
        weight,
        why: "a test".into(),
        pacing: None,
    }
}

fn ctx_for(weight: Weight) -> Context {
    Context::default().with_work(&HqConfig::default().agent_host, &work(weight))
}

fn first(lanes: &[Lane], ctx: &Context) -> String {
    pick_with(lanes, 0, &[], ctx).unwrap().harness
}

/// The built-in code order, as the owner sees it with no routing list of their own.
const CODE_ORDER: [&str; 5] = ["claude-code", "codex", "opencode", "github-copilot", "pi"];

#[test]
fn standard_work_keeps_the_owners_order() {
    let lanes = names(&CODE_ORDER);
    assert_eq!(first(&lanes, &ctx_for(Weight::Standard)), "claude-code");
    assert_eq!(first(&lanes, &Context::default()), "claude-code");
}

#[test]
fn light_work_goes_to_the_weakest_lane_that_can_take_it_and_keeps_the_strong_ones() {
    let mut lanes = names(&CODE_ORDER);
    let ctx = ctx_for(Weight::Light);
    let c = pick_with(&lanes, 0, &[], &ctx).unwrap();
    assert_eq!(c.harness, "pi", "{c:?}");
    assert!(c.reason.contains("light"), "{}", c.reason);
    // The strongest lanes are the last resort for it.
    assert_eq!(c.then.last().map(String::as_str), Some("codex"), "{c:?}");
    // With the light lane gone, the next weakest takes it, in the owner's order among equals.
    lanes.retain(|l| l.name != "pi");
    assert_eq!(first(&lanes, &ctx), "opencode");
}

#[test]
fn heavy_work_goes_to_the_strongest_lane_and_a_light_lane_is_last() {
    let lanes = names(&["pi", "opencode", "github-copilot", "codex", "claude-code"]);
    let c = pick_with(&lanes, 0, &[], &ctx_for(Weight::Heavy)).unwrap();
    assert_eq!(c.harness, "codex", "{c:?}");
    assert_eq!(c.then.last().map(String::as_str), Some("pi"), "{c:?}");
}

#[test]
fn a_lane_running_out_of_allowance_stays_behind_whatever_fits() {
    let mut lanes = names(&["pi", "opencode", "claude-code"]);
    lanes[0].pressure = Some("on course to run out".into());
    let c = pick_with(&lanes, 0, &[], &ctx_for(Weight::Light)).unwrap();
    assert_eq!(c.harness, "opencode", "{c:?}");
}

#[test]
fn an_unusable_or_reserved_lane_is_never_chosen_for_fit() {
    let mut lanes = names(&["pi", "opencode", "claude-code"]);
    lanes[0].unusable = Some("not installed".into());
    lanes[1].reserved = Some("on the meter of HQ's own brain".into());
    assert_eq!(first(&lanes, &ctx_for(Weight::Light)), "claude-code");
}

#[test]
fn the_owners_profile_weight_replaces_the_built_in_guess() {
    let mut cfg = HqConfig::default();
    cfg.agent_host.harness_profiles.insert(
        "opencode-lean".into(),
        HarnessProfileConfig {
            base: "opencode".into(),
            weight: Some("light".into()),
            ..Default::default()
        },
    );
    cfg.agent_host.harness_profiles.insert(
        "codex-spare".into(),
        HarnessProfileConfig {
            base: "codex".into(),
            weight: Some("standard".into()),
            ..Default::default()
        },
    );
    let ctx = Context::default().with_work(&cfg.agent_host, &work(Weight::Light));
    assert_eq!(ctx.ceiling("opencode-lean"), Weight::Light);
    assert_eq!(ctx.ceiling("codex-spare"), Weight::Standard);
    assert_eq!(ctx.ceiling("codex"), Weight::Heavy);
    let lanes = names(&["claude-code", "opencode", "opencode-lean"]);
    assert_eq!(first(&lanes, &ctx), "opencode-lean");
}

fn demoted(name: &str) -> Lane {
    Lane {
        unreliable: Some("100% zero-diff exits over 6 runs".into()),
        ..lane(name)
    }
}

fn idle_for(ctx: &mut Context, harness: &str, secs: i64) {
    ctx.last_run
        .insert(harness.into(), chrono::Utc::now().timestamp() - secs);
}

#[test]
fn a_demoted_lane_left_alone_for_a_while_gets_one_trial_run() {
    let lanes = vec![lane("claude-code"), demoted("opencode")];
    let mut ctx = ctx_for(Weight::Standard);
    // Just used: it stays behind the reliable lane.
    idle_for(&mut ctx, "opencode", 600);
    assert_eq!(first(&lanes, &ctx), "claude-code");
    // Left alone past the line: one trial, with the reason said.
    idle_for(&mut ctx, "opencode", PROBATION_AFTER_SECS + 60);
    let c = pick_with(&lanes, 0, &[], &ctx).unwrap();
    assert_eq!(c.harness, "opencode", "{c:?}");
    assert!(c.reason.contains("trial run"), "{}", c.reason);
    assert!(c.then.contains(&"claude-code".to_string()));
}

#[test]
fn no_trial_for_heavy_work_a_silent_lane_a_reviewers_own_lane_or_a_lane_never_run() {
    let mut ctx = ctx_for(Weight::Heavy);
    idle_for(&mut ctx, "opencode", 86_400);
    let lanes = vec![lane("claude-code"), demoted("opencode")];
    assert_eq!(first(&lanes, &ctx), "claude-code");

    let mut ctx = ctx_for(Weight::Standard);
    idle_for(&mut ctx, "opencode", 86_400);
    let mut mute = demoted("opencode");
    mute.silent = true;
    assert_eq!(first(&[lane("claude-code"), mute], &ctx), "claude-code");

    let avoid = vec!["opencode".to_string()];
    let c = pick_with(&lanes, 0, &avoid, &ctx).unwrap();
    assert_eq!(c.harness, "claude-code", "{c:?}");

    // No record of a run at all: nothing to say it was left alone.
    let ctx = ctx_for(Weight::Standard);
    assert_eq!(first(&lanes, &ctx), "claude-code");
}

#[test]
fn a_trial_is_not_given_to_a_lane_that_cannot_take_the_work() {
    let mut ctx = ctx_for(Weight::Standard);
    idle_for(&mut ctx, "opencode", 86_400);
    let mut down = demoted("opencode");
    down.unusable = Some("cooling down".into());
    assert_eq!(first(&[lane("claude-code"), down], &ctx), "claude-code");
}

// ---- the database side: the shorter window and the last run ----

fn seed_crash(db: &Database, id: &str, harness: &str, days_old: i64) {
    db.with_conn(|c| {
        registry::insert(
            c,
            &registry::NewSession {
                id,
                harness,
                label: id,
                cwd: "/w",
                mission_id: None,
                placement: registry::Placement {
                    host: "local",
                    agent_name: id,
                    workspace_id: "w1",
                    pane_id: "w1:p1",
                },
                purpose: None,
            },
        )?;
        c.execute(
            "UPDATE harness_sessions SET status = 'exited',
                 created_at = datetime('now', ?2) WHERE id = ?1",
            rusqlite::params![id, format!("-{days_old} days")],
        )?;
        registry::record_event(c, id, "exited", "supervisor", Some(r#"{"exit_code":1}"#))?;
        Ok(())
    })
    .unwrap();
}

fn host() -> ScriptedHost {
    ScriptedHost::new(std::path::PathBuf::from("/nonexistent")).without_binary_preflight()
}

#[test]
fn a_failure_older_than_the_routing_window_is_no_longer_held_against_a_lane() {
    let db = Arc::new(Database::open_memory().unwrap());
    let cfg = HqConfig::default();
    let stale = i64::from(ROUTING_WINDOW_DAYS) + 3;
    for i in 0..4 {
        seed_crash(&db, &format!("old-{i}"), "claude-code", stale);
    }
    let c = resolve_auto_for(
        &db,
        &cfg,
        &host(),
        Some(Purpose::Code),
        &[],
        None,
        &Work::standard(),
    )
    .unwrap();
    assert_eq!(c.harness, "claude-code", "{c:?}");
    assert!(!c.reason.contains("demoted"), "{}", c.reason);
}

#[test]
fn failures_inside_the_window_demote_a_lane_that_ran_a_moment_ago() {
    let db = Arc::new(Database::open_memory().unwrap());
    let cfg = HqConfig::default();
    for i in 0..4 {
        seed_crash(&db, &format!("new-{i}"), "claude-code", 0);
    }
    let c = resolve_auto_for(
        &db,
        &cfg,
        &host(),
        Some(Purpose::Code),
        &[],
        None,
        &Work::standard(),
    )
    .unwrap();
    assert_eq!(c.harness, "codex", "{c:?}");
    assert!(c.reason.contains("demoted"), "{}", c.reason);
}

#[test]
fn the_same_demoted_lane_gets_a_trial_once_it_has_been_left_alone() {
    let db = Arc::new(Database::open_memory().unwrap());
    // The owner's own list, so the scripted host's missing session tools do not mute every lane.
    let mut cfg = HqConfig::default();
    cfg.agent_host.routing.code = vec!["claude-code".into(), "codex".into()];
    for i in 0..4 {
        seed_crash(&db, &format!("quiet-{i}"), "claude-code", 2);
    }
    let ctx = Context::load(&db, Purpose::Code);
    let at = ctx.last_run.get("claude-code").copied().unwrap();
    assert!(chrono::Utc::now().timestamp() - at >= 2 * 86_400 - 120);
    let c = resolve_auto_for(
        &db,
        &cfg,
        &host(),
        Some(Purpose::Code),
        &[],
        None,
        &Work::standard(),
    )
    .unwrap();
    assert_eq!(c.harness, "claude-code", "{c:?}");
    assert!(c.reason.contains("trial run"), "{}", c.reason);
    // Heavy work is not the place to find out.
    let c = resolve_auto_for(
        &db,
        &cfg,
        &host(),
        Some(Purpose::Code),
        &[],
        None,
        &work(Weight::Heavy),
    )
    .unwrap();
    assert_eq!(c.harness, "codex", "{c:?}");
}
