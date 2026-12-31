use hq_core::machine_facts::{
    Disk, MachineFacts, Memory, Network, NetworkKind, Power, SCHEMA, Thermal,
};

use super::*;

const GIB: u64 = 1024 * 1024 * 1024;

fn facts(free_gib: u64) -> MachineFacts {
    MachineFacts {
        schema: SCHEMA,
        platform: "macos".into(),
        taken_at: 0,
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
    }
}

fn machine(name: &str, f: Option<MachineFacts>) -> Candidate {
    Candidate {
        name: name.into(),
        is_default: false,
        preferred: false,
        seen: Seen::Answered,
        roles: vec![],
        priority: 100,
        facts_age_secs: f.as_ref().map(|_| 60),
        facts: f,
        live_helpers: 0,
        lane: LaneFit::Usable,
        holds: Holds::Yes,
    }
}

fn need() -> Need {
    Need::new(5.0, Weight::Standard, false)
}

fn host_of(v: &Verdict) -> &str {
    match v {
        Verdict::Placed(p) => &p.host,
        Verdict::Wait(w) => panic!("expected a placement, waited: {w:?}"),
    }
}

fn why_passed<'a>(v: &'a Verdict, host: &str) -> &'a str {
    let list = match v {
        Verdict::Placed(p) => &p.passed_over,
        Verdict::Wait(w) => w,
    };
    list.iter()
        .find(|(h, _)| h == host)
        .map(|(_, w)| w.as_str())
        .unwrap_or_else(|| panic!("{host} was not passed over: {list:?}"))
}

#[test]
fn a_computer_out_of_disk_is_passed_over_for_one_with_room() {
    let a = machine("pro", Some(facts(2)));
    let b = machine("air", Some(facts(80)));
    let v = place(&[a, b], &need());
    assert_eq!(host_of(&v), "air");
    assert!(
        why_passed(&v, "pro").contains("2.0 GB of disk free"),
        "{v:?}"
    );
}

#[test]
fn heavy_work_needs_twice_the_disk() {
    let n = Need::new(5.0, Weight::Heavy, false);
    let a = machine("pro", Some(facts(8)));
    let b = machine("air", Some(facts(40)));
    let v = place(&[a, b], &n);
    assert_eq!(host_of(&v), "air");
    assert!(why_passed(&v, "pro").contains("needs 10"));
    // The same machine takes standard work.
    let v = place(&[machine("pro", Some(facts(8)))], &need());
    assert_eq!(host_of(&v), "pro");
}

#[test]
fn critical_memory_and_a_low_battery_off_a_charger_are_hard_stops() {
    let mut a = facts(100);
    a.memory = Some(Memory {
        free_percent: Some(3.0),
        pressure: Some("critical".into()),
    });
    let mut b = facts(100);
    b.power = Some(Power {
        battery_percent: Some(12),
        on_charger: Some(false),
        ..Default::default()
    });
    let c = machine("ok", Some(facts(100)));
    let v = place(
        &[machine("mem", Some(a)), machine("bat", Some(b)), c],
        &need(),
    );
    assert_eq!(host_of(&v), "ok");
    assert!(why_passed(&v, "mem").contains("critical pressure"));
    assert!(why_passed(&v, "bat").contains("battery at 12%"));
}

#[test]
fn a_low_battery_on_a_charger_is_fine() {
    let mut b = facts(100);
    b.power = Some(Power {
        battery_percent: Some(12),
        on_charger: Some(true),
        ..Default::default()
    });
    let v = place(&[machine("bat", Some(b))], &need());
    assert_eq!(host_of(&v), "bat");
}

#[test]
fn a_computer_that_did_not_answer_or_has_no_usable_agent_is_passed_over() {
    let mut silent = machine("silent", Some(facts(100)));
    silent.seen = Seen::Silent;
    let mut no_lane = machine("nolane", Some(facts(100)));
    no_lane.lane = LaneFit::Unusable("codex: not installed on this host".into());
    let v = place(&[silent, no_lane, machine("ok", None)], &need());
    assert_eq!(host_of(&v), "ok");
    assert!(why_passed(&v, "silent").contains("did not answer"));
    assert!(why_passed(&v, "nolane").contains("not installed"));
}

#[test]
fn a_machine_the_owner_did_not_make_a_helper_host_is_left_alone() {
    let mut a = machine("vault", Some(facts(100)));
    a.roles = vec!["blind_store".into()];
    let mut b = machine("pro", Some(facts(10)));
    b.roles = vec!["helper_host".into(), "voter".into()];
    let v = place(&[a, b], &need());
    assert_eq!(host_of(&v), "pro");
    assert!(why_passed(&v, "vault").contains("not set up as a helper host"));
}

#[test]
fn what_is_not_known_is_never_a_reason() {
    // Never looked at, and facts too old to mean anything: both stay usable.
    let mut never = machine("new", None);
    never.seen = Seen::Never;
    let mut old = machine("old", Some(facts(1)));
    old.facts_age_secs = Some(STALE_SECS + 1);
    let v = place(&[never, old], &need());
    assert!(matches!(v, Verdict::Placed(_)), "{v:?}");
    let Verdict::Placed(p) = &v else {
        unreachable!()
    };
    assert!(p.passed_over.is_empty(), "{p:?}");
}

#[test]
fn a_start_in_a_folder_stays_where_the_folder_is() {
    let n = Need::new(5.0, Weight::Standard, true);
    let mut home = machine("pro", Some(facts(50)));
    home.is_default = true;
    home.holds = Holds::Unknown;
    let mut other = machine("air", Some(facts(500)));
    other.holds = Holds::Unknown;
    let mut has_it = machine("lab", Some(facts(60)));
    has_it.holds = Holds::Yes;
    let mut lacks_it = machine("box", Some(facts(500)));
    lacks_it.holds = Holds::No;
    let v = place(&[home, other, has_it, lacks_it], &n);
    // The default computer and the one known to hold it are the only ones taken.
    let Verdict::Placed(p) = &v else {
        panic!("{v:?}")
    };
    assert_eq!(p.passed_over.len(), 2, "{p:?}");
    assert!(why_passed(&v, "air").contains("not known to hold that folder"));
    assert!(why_passed(&v, "box").contains("not on it"));
}

#[test]
fn the_owners_preferred_computer_beats_a_roomier_one() {
    let mut pro = machine("pro", Some(facts(60)));
    pro.preferred = true;
    let air = machine("air", Some(facts(400)));
    let v = place(&[air, pro], &need());
    assert_eq!(host_of(&v), "pro");
    let Verdict::Placed(p) = &v else {
        unreachable!()
    };
    assert!(
        p.why.contains("you keep this repository's work here"),
        "{p:?}"
    );
}

#[test]
fn a_preferred_computer_is_taken_for_a_folder_even_when_it_cannot_be_asked() {
    let n = Need::new(5.0, Weight::Standard, true);
    let mut pro = machine("pro", Some(facts(60)));
    pro.preferred = true;
    pro.holds = Holds::Unknown;
    let v = place(&[pro], &n);
    assert_eq!(host_of(&v), "pro");
}

#[test]
fn the_default_computer_wins_a_close_call_but_not_a_clear_one() {
    let mut home = machine("pro", Some(facts(60)));
    home.is_default = true;
    let near = machine("air", Some(facts(70)));
    assert_eq!(host_of(&place(&[near, home.clone()], &need())), "pro");
    // Busy home against an idle other computer: the other one takes it.
    let mut loaded = facts(60);
    loaded.load_1m = Some(24.0);
    let mut busy_home = machine("pro", Some(loaded));
    busy_home.is_default = true;
    let idle = machine("air", Some(facts(70)));
    assert_eq!(host_of(&place(&[busy_home, idle], &need())), "air");
}

#[test]
fn helpers_already_running_spread_the_next_start() {
    let mut a = machine("pro", Some(facts(60)));
    a.is_default = true;
    a.live_helpers = 6;
    let b = machine("air", Some(facts(60)));
    assert_eq!(host_of(&place(&[a, b], &need())), "air");
}

#[test]
fn power_network_and_heat_move_the_score() {
    let mut plugged = facts(60);
    plugged.power = Some(Power {
        battery_percent: Some(90),
        on_charger: Some(true),
        ..Default::default()
    });
    let mut battery = facts(60);
    battery.power = Some(Power {
        battery_percent: Some(90),
        on_charger: Some(false),
        ..Default::default()
    });
    let v = place(
        &[
            machine("bat", Some(battery)),
            machine("wall", Some(plugged)),
        ],
        &need(),
    );
    assert_eq!(host_of(&v), "wall");

    let mut cell = facts(60);
    cell.network = Some(Network {
        kind: NetworkKind::Cellular,
        metered: Some(true),
    });
    let v = place(
        &[
            machine("cell", Some(cell)),
            machine("wifi", Some(facts(60))),
        ],
        &need(),
    );
    assert_eq!(host_of(&v), "wifi");

    let mut hot = facts(60);
    hot.thermal = Some(Thermal {
        celsius: Some(95.0),
        throttled: Some(true),
    });
    let v = place(
        &[machine("hot", Some(hot)), machine("cool", Some(facts(60)))],
        &need(),
    );
    assert_eq!(host_of(&v), "cool");
}

#[test]
fn the_owners_priority_orders_otherwise_equal_computers() {
    let mut first = machine("zeta", Some(facts(60)));
    first.priority = 10;
    let second = machine("alpha", Some(facts(60)));
    assert_eq!(host_of(&place(&[second, first], &need())), "zeta");
}

#[test]
fn heavy_work_likes_more_cores() {
    let n = Need::new(5.0, Weight::Heavy, false);
    let mut big = facts(80);
    big.cpus = 12;
    let mut small = facts(80);
    small.cpus = 4;
    let v = place(
        &[machine("small", Some(small)), machine("big", Some(big))],
        &n,
    );
    assert_eq!(host_of(&v), "big");
}

#[test]
fn a_start_that_fits_nowhere_waits_and_says_why_in_words_the_queue_knows() {
    let a = machine("pro", Some(facts(1)));
    let mut b = machine("air", Some(facts(100)));
    b.seen = Seen::Silent;
    let v = place(&[a, b], &need());
    let Verdict::Wait(reasons) = &v else {
        panic!("{v:?}")
    };
    assert_eq!(reasons.len(), 2);
    let words = wait_message(reasons);
    assert!(words.starts_with(WAIT_WORDS), "{words}");
    assert!(words.contains("pro (only 1.0 GB"), "{words}");
    assert!(crate::harness_session::choose::is_lane_wait(&words));
}

#[test]
fn the_choice_is_the_same_whatever_order_the_computers_come_in() {
    let make = || {
        vec![
            machine("b", Some(facts(60))),
            machine("a", Some(facts(60))),
            machine("c", Some(facts(60))),
        ]
    };
    let mut rev = make();
    rev.reverse();
    assert_eq!(
        host_of(&place(&make(), &need())),
        host_of(&place(&rev, &need()))
    );
}

#[test]
fn the_reply_names_where_it_went_and_who_was_passed_over() {
    let v = place(
        &[
            machine("pro", Some(facts(1))),
            machine("air", Some(facts(90))),
        ],
        &need(),
    );
    let Verdict::Placed(p) = v else { panic!() };
    let j = p.to_json();
    assert_eq!(j["host"], "air");
    assert_eq!(j["passed_over"][0]["host"], "pro");
    assert!(j["why"].as_str().unwrap().starts_with("air: 90 GB free"));
}

#[test]
fn a_computer_known_to_lack_a_needed_program_is_passed_over() {
    let mut bare = facts(500);
    bare.installed = vec!["claude".into()];
    let mut rust = facts(50);
    rust.installed = vec!["claude".into(), "cargo".into()];
    let mut need = need();
    need.programs = vec!["cargo".into()];
    let pair = [machine("air", Some(bare)), machine("pro", Some(rust))];
    let v = place(&pair, &need);
    assert_eq!(why_passed(&v, "air"), "it has no cargo");
    // A computer that never said what it has is not passed over for it.
    let silent = place(&[machine("old", Some(facts(50)))], &need);
    assert_eq!(host_of(&silent), "old");
}
