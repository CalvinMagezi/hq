use super::*;
use crate::machine_facts::{Attached, Disk, Memory, Network, Power};

const NOW: i64 = 1_798_880_400;

fn lab() -> Plan {
    Plan::parse(include_str!("samples/h1-lab-plan.json")).unwrap()
}

fn run(plan: &Plan) -> Report {
    decide(plan, plan.devices.as_deref().unwrap(), plan.now.unwrap())
}

fn of<'a>(report: &'a Report, job: &str) -> &'a Decision {
    report.decisions.iter().find(|d| d.job == job).unwrap()
}

fn reasons(d: &Decision, node: &str) -> String {
    d.excluded
        .iter()
        .filter(|e| e.node_id == node)
        .flat_map(|e| e.blockers.iter().map(|b| b.reason.as_str()))
        .collect::<Vec<_>>()
        .join("; ")
}

/// A mains computer granted `lab`, with fresh readings.
fn desk(id: &str) -> Advertisement {
    Advertisement {
        schema: ADVERTISEMENT_SCHEMA.into(),
        node_id: id.into(),
        platform: Some("linux".into()),
        software: Some(vec!["node".into()]),
        free_bytes: Some(100 << 30),
        on_charger: Some(true),
        advertised_at: Some(NOW - 60),
        expires_at: Some(NOW + 600),
        ..Default::default()
    }
}

fn plan(jobs: Vec<Job>) -> Plan {
    Plan {
        schema: PLAN_SCHEMA.into(),
        jobs,
        ..Default::default()
    }
}

fn send(id: &str, bytes: u64) -> Job {
    Job {
        id: id.into(),
        bytes,
        ..Default::default()
    }
}

#[test]
fn the_lab_sample_places_the_summary_and_defers_the_model() {
    let report = run(&lab());
    let summary = of(&report, "send-summary");
    assert_eq!(summary.node_id.as_deref(), Some("node-a"));
    let model = of(&report, "send-model");
    assert_eq!(model.status, Status::Deferred);
    assert!(
        reasons(model, "node-a").contains("1.9 MB is left of today's 50.0 MB"),
        "{}",
        reasons(model, "node-a")
    );
    assert_eq!(
        model.next.as_deref(),
        Some("node-a: the daily allowance resets, or it is on a free link")
    );
    let a = report.nodes.iter().find(|n| n.node_id == "node-a").unwrap();
    assert_eq!(
        (a.reserved_bytes, a.remaining_today_bytes),
        (100_000, Some(1_900_000))
    );
}

#[test]
fn the_charging_desktop_renders_and_the_phone_keeps_capturing() {
    let report = run(&lab());
    assert_eq!(of(&report, "capture-m1").node_id.as_deref(), Some("node-a"));
    let render = of(&report, "render-room");
    assert_eq!(render.node_id.as_deref(), Some("node-b"));
    assert_eq!(render.meets_deadline, Some(true));
    assert!(reasons(render, "node-a").contains("you keep it for capture, sync"));
    assert!(reasons(render, "node-c").contains("12% and not on a charger"));
}

#[test]
fn a_job_beside_a_marker_waits_and_says_what_would_clear_it() {
    let report = run(&lab());
    let flash = of(&report, "flash-sensor-board");
    assert_eq!(flash.status, Status::Deferred);
    assert_eq!(
        flash.excluded.len(),
        3,
        "every device has a reason: {flash:?}"
    );
    assert!(reasons(flash, "node-c").contains("nothing says it is beside m1"));
    // node-c needs charging and a presence claim; node-a is kept for other work for good.
    assert_eq!(
        flash.next.as_deref(),
        Some("node-c: someone confirms it is beside m1, and it is charging and cool")
    );
}

#[test]
fn a_presence_claim_expires_and_cannot_be_open_ended() {
    for (from, until) in [(NOW - 100, NOW), (NOW - 10, NOW + 13 * 3600)] {
        let mut p = plan(vec![Job {
            id: "walk".into(),
            beside: Some(Marker {
                site: "lab-01".into(),
                marker: "m1".into(),
            }),
            ..Default::default()
        }]);
        p.presence = vec![Presence {
            node_id: "node-a".into(),
            site: "lab-01".into(),
            marker: "m1".into(),
            from,
            until,
        }];
        let report = decide(&p, &[desk("node-a")], NOW);
        assert_eq!(
            report.decisions[0].status,
            Status::Deferred,
            "{from}..{until}"
        );
    }
}

#[test]
fn a_device_cannot_grant_itself_a_scope() {
    let p = plan(vec![Job {
        id: "work".into(),
        scope: Some("lab-01".into()),
        ..Default::default()
    }]);
    let mut ad = desk("node-a");
    ad.site_id = Some("lab-01".into());
    let report = decide(&p, &[ad], NOW);
    let d = &report.decisions[0];
    assert_eq!(d.status, Status::Deferred);
    assert!(d.excluded[0].blockers[0].unblocks_when.is_none());
    assert_eq!(
        d.next.as_deref(),
        Some("no device here can take this job as written")
    );
}

#[test]
fn unknown_metering_holds_bulk_and_lets_a_small_send_go() {
    let report = decide(
        &plan(vec![send("big", 6_000_000), send("small", 100_000)]),
        &[desk("node-a")],
        NOW,
    );
    assert!(reasons(of(&report, "big"), "node-a").contains("nobody knows whether"));
    assert_eq!(of(&report, "small").status, Status::Placed);

    let mut p = plan(vec![send("big", 6_000_000)]);
    p.declared.insert(
        "node-a".into(),
        Declared {
            metered: Some(false),
            daily_cap_bytes: Some(1),
            ..Default::default()
        },
    );
    let report = decide(&p, &[desk("node-a")], NOW);
    assert_eq!(
        report.decisions[0].status,
        Status::Placed,
        "a free link has no cap"
    );
}

#[test]
fn jobs_placed_together_share_one_allowance_and_one_disk() {
    let mut p = plan(vec![send("one", 1_500_000), send("two", 1_500_000)]);
    p.declared.insert(
        "node-a".into(),
        Declared {
            daily_cap_bytes: Some(2_000_000),
            used_today_bytes: Some(0),
            ..Default::default()
        },
    );
    let report = decide(&p, &[desk("node-a")], NOW);
    assert_eq!(report.decisions[0].status, Status::Placed);
    assert!(reasons(&report.decisions[1], "node-a").contains("held by other jobs"));

    let mut full = desk("node-a");
    full.free_bytes = Some(1_000_000);
    let report = decide(
        &plan(vec![send("one", 600_000), send("two", 600_000)]),
        &[full],
        NOW,
    );
    assert_eq!(report.decisions[0].status, Status::Placed);
    assert!(reasons(&report.decisions[1], "node-a").contains("disk free"));
}

#[test]
fn an_allowance_nobody_has_counted_holds_bulk() {
    let mut p = plan(vec![send("big", 2_000_000)]);
    p.declared.insert(
        "node-a".into(),
        Declared {
            daily_cap_bytes: Some(50_000_000),
            ..Default::default()
        },
    );
    let report = decide(&p, &[desk("node-a")], NOW);
    assert!(reasons(&report.decisions[0], "node-a").contains("is not known"));

    // HQ's own count fills it in, and off mobile data Wi-Fi counts too.
    let mut counted = desk("node-a");
    counted.link = Some("wifi".into());
    counted.hq_mobile_bytes_today = Some(1_000_000);
    counted.hq_wifi_bytes_today = Some(48_000_000);
    let report = decide(&p, &[counted], NOW);
    assert!(reasons(&report.decisions[0], "node-a").contains("1.0 MB is left"));
}

#[test]
fn old_silent_and_unreported_devices_are_passed_over() {
    let mut old = desk("old");
    old.expires_at = Some(NOW);
    let mut silent = desk("silent");
    silent.answered = Some(false);
    let mut skewed = desk("skewed");
    skewed.advertised_at = Some(NOW + 3600);
    let mut blank = desk("blank");
    blank.advertised_at = None;
    blank.expires_at = None;
    let report = decide(
        &plan(vec![send("s", 1)]),
        &[old, silent, skewed, blank],
        NOW,
    );
    let d = &report.decisions[0];
    assert_eq!(d.status, Status::Deferred);
    assert!(reasons(d, "old").contains("minutes old"));
    assert!(reasons(d, "silent").contains("did not answer"));
    assert!(reasons(d, "skewed").contains("clock is wrong"));
    assert!(reasons(d, "blank").contains("never reported"));
}

#[test]
fn unsaid_is_not_proof_of_hardware_or_disk() {
    let mut ad = desk("node-a");
    ad.peripherals = None;
    ad.free_bytes = None;
    ad.software = None;
    let job = Job {
        id: "j".into(),
        peripherals: vec!["serial".into()],
        programs: vec!["node".into(), "blender".into()],
        ..Default::default()
    };
    let report = decide(&plan(vec![job]), &[ad], NOW);
    let said = reasons(&report.decisions[0], "node-a");
    for want in [
        "what is attached",
        "what programs it has",
        "does not look for 'blender'",
        "disk",
    ] {
        assert!(said.contains(want), "{want}: {said}");
    }
}

#[test]
fn a_deadline_ranks_first_then_bytes_then_power() {
    let mut battery = desk("battery");
    battery.on_charger = Some(false);
    battery.battery_percent = Some(90);
    let mains = desk("mains");
    let job = |already_on: &[&str]| Job {
        id: "r".into(),
        bytes: 500_000,
        already_on: already_on.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    };
    let devices = [battery, mains];
    let report = decide(&plan(vec![job(&[])]), &devices, NOW);
    assert_eq!(report.decisions[0].node_id.as_deref(), Some("mains"));
    let report = decide(&plan(vec![job(&["battery"])]), &devices, NOW);
    assert_eq!(report.decisions[0].node_id.as_deref(), Some("battery"));

    // With the mains device already busy past the deadline, the other one is the only one in time.
    let long = Job {
        id: "a".into(),
        seconds: Some(900),
        deadline: Some(NOW + 900),
        only_nodes: vec!["mains".into()],
        ..Default::default()
    };
    let urgent = Job {
        id: "b".into(),
        seconds: Some(100),
        deadline: Some(NOW + 950),
        ..Default::default()
    };
    let report = decide(&plan(vec![urgent, long]), &devices, NOW);
    assert_eq!(
        report.decisions[0].job, "a",
        "the earliest deadline goes first"
    );
    assert_eq!(report.decisions[1].node_id.as_deref(), Some("battery"));
    assert_eq!(report.decisions[1].meets_deadline, Some(true));
}

#[test]
fn the_same_plan_gives_the_same_report() {
    assert_eq!(run(&lab()), run(&lab()));
}

#[test]
fn a_plan_with_a_typo_a_new_version_or_a_repeated_name_is_refused() {
    for (text, want) in [
        (
            r#"{"schema":"hq.placement_plan.v1","jobs":[{"id":"a","min_free":1}]}"#,
            "unknown field",
        ),
        (r#"{"schema":"hq.placement_plan.v2","jobs":[]}"#, "HQ reads"),
        (
            r#"{"schema":"hq.placement_plan.v1","jobs":[{"id":"a"},{"id":"a"}]}"#,
            "two jobs",
        ),
        (
            r#"{"schema":"hq.placement_plan.v1","devices":[{"schema":"hq.capability.v2","node_id":"x"}],"jobs":[]}"#,
            "advertises",
        ),
    ] {
        let err = Plan::parse(text).unwrap_err().to_string();
        assert!(err.contains(want), "{want}: {err}");
    }
}

#[test]
fn an_advertisement_carries_what_the_facts_say_and_leaves_out_what_they_do_not() {
    let facts = MachineFacts {
        platform: "linux".into(),
        disks: vec![Disk {
            mount: "/".into(),
            total_bytes: 10,
            free_bytes: 7,
        }],
        power: Some(Power {
            on_charger: Some(true),
            ..Default::default()
        }),
        network: Some(Network {
            kind: NetworkKind::Cellular,
            metered: Some(true),
        }),
        memory: Some(Memory {
            free_percent: None,
            pressure: Some("critical".into()),
        }),
        installed: vec!["git".into(), "a-word-a-machine-chose".into()],
        attached: Some(Attached {
            serial_ports: vec!["/dev/ttyUSB0".into()],
            android: None,
        }),
        ..Default::default()
    };
    let row = Row {
        node_id: "node-a".into(),
        facts_at: Some(100),
        ..Default::default()
    };
    let ad = advertise(row, Some(&facts), 60);
    assert_eq!(ad.software, Some(vec!["git".to_string()]));
    assert_eq!(ad.peripherals, Some(vec!["serial".to_string()]));
    assert_eq!((ad.free_bytes, ad.expires_at), (Some(7), Some(160)));
    assert_eq!(
        (ad.link.as_deref(), ad.metered),
        (Some("cellular"), Some(true))
    );
    assert_eq!(
        (ad.memory_critical, ad.hot, ad.arch),
        (Some(true), None, None)
    );

    let never = advertise(
        Row {
            node_id: "x".into(),
            ..Default::default()
        },
        None,
        60,
    );
    assert_eq!(
        (never.advertised_at, never.software, never.free_bytes),
        (None, None, None)
    );
}

/// The shared site-lab samples carry only the core fields, with one deliberately expired.
#[test]
fn the_shared_site_lab_advertisements_are_read_and_the_expired_one_is_passed_over() {
    let devices: Vec<Advertisement> = serde_json::from_str(include_str!(
        "../../../../fixtures/site-lab/v1/site/capabilities.json"
    ))
    .unwrap();
    assert!(devices.iter().all(|d| d.schema == ADVERTISEMENT_SCHEMA));
    let report = decide(
        &plan(vec![Job {
            id: "j".into(),
            ..Default::default()
        }]),
        &devices,
        1_898_500_000,
    );
    let d = &report.decisions[0];
    assert_eq!(d.node_id.as_deref(), Some("node-a"));
    assert!(reasons(d, "node-b").contains("minutes old"), "{d:?}");
    assert!(reasons(d, "node-c").is_empty());
}
