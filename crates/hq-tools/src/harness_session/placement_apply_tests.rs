use std::sync::Arc;

use hq_core::machine_facts::{Disk, MachineFacts, SCHEMA};

use super::*;
use crate::agent_host::scripted::ScriptedHost;

const GIB: u64 = 1024 * 1024 * 1024;
const NOW: i64 = 1_800_000_000;

fn host(name: &str) -> Host {
    Arc::new(
        ScriptedHost::new(std::path::PathBuf::from("/nonexistent"))
            .named(name)
            .without_binary_preflight(),
    )
}

fn cfg(default_host: &str) -> HqConfig {
    let mut cfg = HqConfig::default();
    cfg.agent_host.default_host = default_host.to_string();
    cfg
}

fn db() -> Arc<Database> {
    Arc::new(Database::open_memory().unwrap())
}

/// A look at `name` that found this much disk free, a minute ago.
fn look(db: &Database, name: &str, free_gib: u64) {
    let f = MachineFacts {
        schema: SCHEMA,
        platform: "macos".into(),
        taken_at: NOW - 60,
        uptime_secs: None,
        disks: vec![Disk {
            mount: "/".into(),
            total_bytes: 500 * GIB,
            free_bytes: free_gib * GIB,
        }],
        power: None,
        thermal: None,
        memory: None,
        load_1m: None,
        cpus: 8,
        network: None,
        hq: None,
        installed: vec![],
        top_processes: vec![],
        ..Default::default()
    };
    machines::note_facts(
        db,
        name,
        name,
        "desktop",
        &serde_json::to_string(&f).unwrap(),
        NOW - 60,
        "[]",
        NOW - 60,
    )
    .unwrap();
}

fn ask<'a>(work: &'a Work) -> Ask<'a> {
    Ask {
        purpose: Purpose::Code,
        work,
        harness: None,
        cwd: None,
        repo: None,
    }
}

fn plan(db: &Arc<Database>, cfg: &HqConfig, hosts: &[Host], ask: &Ask<'_>) -> Option<Verdict> {
    decide(db, cfg, hosts, ask, &Value::Null, NOW).map(|d| d.verdict)
}

fn placed(v: Option<Verdict>) -> placement::Placed {
    match v {
        Some(Verdict::Placed(p)) => p,
        other => panic!("expected a placement, got {other:?}"),
    }
}

#[test]
fn one_computer_or_the_switch_off_leaves_the_start_alone() {
    let db = db();
    let work = Work::standard();
    let one = [host("pro")];
    assert!(plan(&db, &cfg("pro"), &one, &ask(&work)).is_none());

    let two = [host("pro"), host("air")];
    let mut off = cfg("pro");
    off.agent_host.placement.enabled = false;
    assert!(plan(&db, &off, &two, &ask(&work)).is_none());
}

#[test]
fn the_default_computer_is_kept_when_both_are_fine() {
    let db = db();
    look(&db, "pro", 80);
    look(&db, "air", 80);
    let work = Work::standard();
    let two = [host("air"), host("pro")];
    let p = placed(plan(&db, &cfg("pro"), &two, &ask(&work)));
    assert_eq!(p.host, "pro");
}

#[test]
fn a_default_computer_out_of_disk_hands_the_start_to_the_other() {
    let db = db();
    look(&db, "pro", 2);
    look(&db, "air", 80);
    let work = Work::standard();
    let two = [host("pro"), host("air")];
    let p = placed(plan(&db, &cfg("pro"), &two, &ask(&work)));
    assert_eq!(p.host, "air");
    assert!(p.passed_over[0].1.contains("2.0 GB of disk free"), "{p:?}");
}

#[test]
fn facts_an_hour_old_do_not_count() {
    let db = db();
    // pro looked out of disk, but long ago.
    let f = serde_json::json!({"schema": 1, "platform": "macos", "taken_at": 0, "cpus": 8,
        "disks": [{"mount": "/", "total_bytes": 500 * GIB, "free_bytes": GIB}]});
    machines::note_facts(
        &db,
        "pro",
        "pro",
        "desktop",
        &f.to_string(),
        NOW - 7200,
        "[]",
        NOW - 60,
    )
    .unwrap();
    look(&db, "air", 80);
    let work = Work::standard();
    let two = [host("pro"), host("air")];
    let p = placed(plan(&db, &cfg("pro"), &two, &ask(&work)));
    assert_eq!(p.host, "pro", "{p:?}");
    assert!(p.passed_over.is_empty());
}

#[test]
fn a_repository_the_owner_keeps_on_one_computer_goes_there() {
    let db = db();
    look(&db, "pro", 80);
    look(&db, "air", 80);
    let work = Work::standard();
    let mut c = cfg("pro");
    c.agent_host
        .placement
        .repo_hosts
        .insert("kibiina".into(), "air".into());
    let two = [host("pro"), host("air")];
    let a = Ask {
        cwd: Some("/work/kibiina"),
        ..ask(&work)
    };
    // The remote cannot be asked whether the folder is there, but the owner said it is.
    let p = placed(plan(&db, &c, &two, &a));
    assert_eq!(p.host, "air");
    // By owner/name too.
    let a = Ask {
        repo: Some("someone/kibiina"),
        ..ask(&work)
    };
    assert_eq!(placed(plan(&db, &c, &two, &a)).host, "air");
    // Another repository is not moved.
    let a = Ask {
        cwd: Some("/work/other"),
        ..ask(&work)
    };
    assert_eq!(placed(plan(&db, &c, &two, &a)).host, "pro");
}

#[test]
fn a_start_in_a_folder_is_not_sent_to_a_computer_not_known_to_hold_it() {
    let db = db();
    look(&db, "pro", 3);
    look(&db, "air", 400);
    let work = Work::standard();
    let two = [host("pro"), host("air")];
    let a = Ask {
        cwd: Some("/work/app"),
        ..ask(&work)
    };
    // The roomy computer is not known to hold the folder and the default has no room: it waits.
    match plan(&db, &cfg("pro"), &two, &a) {
        Some(Verdict::Wait(reasons)) => {
            assert!(
                reasons
                    .iter()
                    .any(|(h, w)| h == "air" && w.contains("folder"))
            );
        }
        other => panic!("expected a wait, got {other:?}"),
    }
}

#[test]
fn a_computer_with_no_usable_agent_is_passed_over_and_when_none_has_one_placement_steps_aside() {
    let db = db();
    look(&db, "pro", 80);
    look(&db, "air", 80);
    let work = Work::standard();
    let two = [host("pro"), host("air")];
    let named = Ask {
        harness: Some("claude-code"),
        ..ask(&work)
    };
    hq_db::helper_status::record(&db, "pro", "claude-code", false, None, None).unwrap();
    let p = placed(plan(&db, &cfg("pro"), &two, &named));
    assert_eq!(p.host, "air");
    assert!(p.passed_over[0].1.contains("claude-code"), "{p:?}");

    hq_db::helper_status::record(&db, "air", "claude-code", false, None, None).unwrap();
    assert!(plan(&db, &cfg("pro"), &two, &named).is_none());
}

#[test]
fn a_computer_that_did_not_answer_its_last_look_is_passed_over() {
    let db = db();
    look(&db, "pro", 80);
    look(&db, "air", 80);
    machines::note_silent(&db, "pro", "pro", NOW - 10).unwrap();
    let work = Work::standard();
    let two = [host("pro"), host("air")];
    let p = placed(plan(&db, &cfg("pro"), &two, &ask(&work)));
    assert_eq!(p.host, "air");
    assert!(p.passed_over[0].1.contains("did not answer"));
}

#[test]
fn helpers_running_on_the_default_computer_spread_the_next_start() {
    use hq_db::harness_sessions_registry as registry;
    let db = db();
    look(&db, "pro", 80);
    look(&db, "air", 80);
    for i in 0..5 {
        let id = format!("hs-{i}");
        db.with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id: &id,
                    harness: "claude-code",
                    label: &id,
                    cwd: "/w",
                    mission_id: None,
                    placement: registry::Placement {
                        host: "pro",
                        agent_name: &id,
                        workspace_id: "w1",
                        pane_id: "w1:p1",
                    },
                    purpose: None,
                },
            )
        })
        .unwrap();
    }
    let work = Work::standard();
    let two = [host("pro"), host("air")];
    let p = placed(plan(&db, &cfg("pro"), &two, &ask(&work)));
    assert_eq!(p.host, "air", "{p:?}");
}

#[test]
fn a_start_that_fits_nowhere_waits() {
    let db = db();
    look(&db, "pro", 1);
    look(&db, "air", 2);
    let work = Work::standard();
    let two = [host("pro"), host("air")];
    let Some(Verdict::Wait(reasons)) = plan(&db, &cfg("pro"), &two, &ask(&work)) else {
        panic!("expected a wait");
    };
    assert!(crate::harness_session::choose::is_lane_wait(
        &placement::wait_message(&reasons)
    ));
}

#[test]
fn a_named_computer_without_the_needed_program_is_refused_with_one_that_has_it() {
    let db = hq_db::Database::open_memory().unwrap();
    for (name, has) in [("air", "claude"), ("laptop", "cargo")] {
        let facts = hq_core::machine_facts::MachineFacts {
            installed: vec![has.to_string()],
            ..Default::default()
        };
        let json = serde_json::to_string(&facts).unwrap();
        hq_db::machines::note_facts(&db, name, name, "laptop", &json, 1, "[]", 1).unwrap();
    }
    let args = serde_json::json!({ "needs": ["Cargo", "a made up program"] });
    let why = named_host_lacks(&db, "air", &args).unwrap();
    assert!(
        why.starts_with("air has no cargo") && why.contains("laptop can"),
        "{why}"
    );
    assert_eq!(named_host_lacks(&db, "laptop", &args), None);
    let bare = serde_json::to_string(&hq_core::machine_facts::MachineFacts {
        installed: vec!["git".into()],
        ..Default::default()
    })
    .unwrap();
    hq_db::machines::note_facts(&db, "native", "native", "hub", &bare, 1, "[]", 1).unwrap();
    let why = named_host_lacks(&db, "local", &args).expect("local is the native computer");
    assert!(why.starts_with("local has no cargo"), "{why}");
    assert_eq!(named_host_lacks(&db, "air", &serde_json::json!({})), None);
}
