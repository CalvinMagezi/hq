use super::*;
use hq_core::machine_facts::{Disk, Memory, Network, NetworkKind, Power, Thermal};

const NOW: i64 = 1_800_000_000;

fn own() -> MachineFacts {
    MachineFacts {
        schema: SCHEMA,
        platform: "linux".into(),
        taken_at: NOW,
        uptime_secs: Some(3600),
        disks: vec![Disk {
            mount: "/data".into(),
            total_bytes: 64 << 30,
            free_bytes: 12 << 30,
        }],
        load_1m: Some(0.7),
        cpus: 8,
        ..Default::default()
    }
}

fn app(at: i64) -> MachineFacts {
    MachineFacts {
        schema: SCHEMA,
        platform: "android".into(),
        taken_at: at,
        power: Some(Power {
            battery_percent: Some(81),
            on_charger: Some(false),
            health: Some("good".into()),
            charge_type: Some("none".into()),
            saver: Some(false),
            ..Default::default()
        }),
        thermal: Some(Thermal {
            celsius: Some(31.5),
            throttled: Some(false),
        }),
        memory: Some(Memory {
            free_percent: Some(22.0),
            pressure: None,
        }),
        network: Some(Network {
            kind: NetworkKind::Wifi,
            metered: None,
        }),
        ..Default::default()
    }
}

#[test]
fn the_apps_report_and_the_hubs_own_reads_become_one_set_of_facts() {
    let m = merge(own(), Some(&app(NOW - 60)), NOW);
    assert_eq!(m.platform, "android");
    assert_eq!(m.power.as_ref().unwrap().battery_percent, Some(81));
    assert_eq!(m.power.as_ref().unwrap().health.as_deref(), Some("good"));
    assert_eq!(m.disks.len(), 1);
    assert_eq!(m.load_1m, Some(0.7));
    // Each part carries its own time: the app's groups are a minute old, the disk is now.
    assert_eq!(m.parts_at["power"], NOW - 60);
    assert_eq!(m.parts_at["disks"], NOW);
}

#[test]
fn a_part_the_app_measured_too_long_ago_is_not_shown_and_a_fresh_one_still_is() {
    let mut a = app(NOW - 3600);
    a.parts_at.insert("network".into(), NOW - 30);
    let m = merge(own(), Some(&a), NOW);
    assert!(
        m.power.is_none(),
        "an hour-old battery figure is worse than none"
    );
    assert!(m.thermal.is_none() && m.memory.is_none());
    assert_eq!(m.network.as_ref().unwrap().kind, NetworkKind::Wifi);
    assert!(!m.parts_at.contains_key("power"));
    assert_eq!(m.parts_at["network"], NOW - 30);
}

#[test]
fn a_report_from_a_clock_in_the_future_is_not_used() {
    let m = merge(own(), Some(&app(NOW + 600)), NOW);
    assert!(m.power.is_none());
}

#[test]
fn no_report_still_gives_the_disk_load_and_uptime() {
    let m = merge(own(), None, NOW);
    assert!(m.power.is_none());
    assert_eq!(m.uptime_secs, Some(3600));
    assert_eq!(m.parts_at["disks"], NOW);
}

#[test]
fn the_file_is_parsed_bounded_and_a_newer_schema_or_junk_is_refused() {
    let mut f = app(NOW);
    f.power.as_mut().unwrap().health = Some("<script>".into());
    f.power.as_mut().unwrap().battery_percent = Some(250);
    f.parts_at.insert("bogus".into(), 5);
    let parsed = parse(&serde_json::to_vec(&f).unwrap()).unwrap();
    let p = parsed.power.unwrap();
    assert_eq!(p.health, None, "health is a word from a closed list");
    assert_eq!(p.battery_percent, None);
    assert!(!parsed.parts_at.contains_key("bogus"));

    let mut newer = serde_json::to_value(app(NOW)).unwrap();
    newer["schema"] = serde_json::json!(SCHEMA + 1);
    assert!(parse(newer.to_string().as_bytes()).is_none());
    assert!(parse(b"not json").is_none());
    assert!(parse(&vec![b' '; MAX_REPORT_BYTES + 1]).is_none());
}

#[test]
fn a_phone_holds_the_queue_only_on_a_fresh_low_or_overheating_battery() {
    let app = |power: &str| {
        let body = format!(
            r#"{{"schema":1,"platform":"android","taken_at":1000,"power":{power},"parts_at":{{"power":1000}}}}"#
        );
        parse(body.as_bytes()).unwrap()
    };
    let low = app(r#"{"battery_percent":19,"on_charger":false}"#);
    assert!(hold_reason_from(&low, 1000).unwrap().contains("19%"));
    // Old or from the future: a stopped app must not stall the queue.
    assert_eq!(hold_reason_from(&low, 1000 + FRESH_SECS + 1), None);
    assert_eq!(hold_reason_from(&low, 999), None);
    for fine in [
        r#"{"battery_percent":20,"on_charger":false}"#,
        r#"{"battery_percent":3,"on_charger":true}"#,
        r#"{"battery_percent":3}"#,
    ] {
        assert_eq!(hold_reason_from(&app(fine), 1000), None, "{fine}");
    }
    let hot = app(r#"{"battery_percent":90,"on_charger":true,"health":"overheat"}"#);
    assert!(
        hold_reason_from(&hot, 1000)
            .unwrap()
            .contains("overheating")
    );
}
