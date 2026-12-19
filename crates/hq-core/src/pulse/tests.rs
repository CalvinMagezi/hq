use super::*;

const HOUR: i64 = 3600;
/// Kampala: UTC+3. Midnight local is 21:00 UTC the day before.
const OFFSET: i64 = 3 * HOUR;
/// 2026-12-19 00:00 UTC, a Saturday.
const DAY: i64 = 1_797_638_400;

fn at(h: i64, m: i64) -> i64 {
    // Local wall clock on DAY.
    DAY - OFFSET + h * HOUR + m * 60
}

/// The owner's last sign: yesterday at 18:00, so every moment the tests use is later.
fn seen() -> i64 {
    at(18, 0) - 24 * HOUR
}

fn sleep() -> Option<Sleep> {
    Sleep::parse("21:00-07:00", OFFSET)
}

fn facts(now: i64) -> Facts {
    Facts {
        now,
        owner_last_seen: Some(seen()),
        looking: false,
        sleep: sleep(),
        live: Live::default(),
        open: Open {
            review: 2,
            ..Default::default()
        },
        hash: "h1".into(),
        progress_hash: "p1".into(),
        lane_free_at: None,
    }
}

fn episode() -> Episode {
    Episode::fresh(seen(), "")
}

#[test]
fn sleep_hours_wrap_midnight_and_hold_to_the_end() {
    let s = sleep().unwrap();
    assert!(s.contains(at(21, 0)) && s.contains(at(23, 59)) && s.contains(at(0, 0)));
    assert!(s.contains(at(6, 59)) && !s.contains(at(7, 0)) && !s.contains(at(20, 59)));
    assert_eq!(s.hold(at(1, 30)), at(7, 0));
    assert_eq!(s.hold(at(22, 10)), at(7, 0) + 24 * HOUR);
    assert_eq!(s.hold(at(12, 0)), at(12, 0));
    assert!(Sleep::parse("", 0).is_none() && Sleep::parse("21:00-21:00", 0).is_none());
    // A same-day window.
    let nap = Sleep::parse("13:00-14:00", 0).unwrap();
    assert!(nap.contains(13 * HOUR) && !nap.contains(14 * HOUR));
    assert_eq!(nap.hold(13 * HOUR + 5), 14 * HOUR);
}

#[test]
fn with_no_live_work_and_nothing_open_nothing_happens() {
    let mut f = facts(at(22, 0));
    f.open = Open::default();
    let step = plan(&episode(), &f);
    assert_eq!(step.action, Action::Nothing(Why::NoOpenWork));
    assert_eq!(step.next, episode());
}

#[test]
fn the_owner_here_or_looking_keeps_the_pulse_quiet() {
    let mut f = facts(seen() + 5 * 60);
    assert_eq!(plan(&episode(), &f).action, Action::Nothing(Why::OwnerHere));
    f = facts(at(23, 0));
    f.looking = true;
    assert_eq!(plan(&episode(), &f).action, Action::Nothing(Why::OwnerHere));
}

#[test]
fn live_work_keeps_the_pulse_quiet() {
    let mut f = facts(at(22, 0));
    f.live.helpers = 1;
    assert_eq!(plan(&episode(), &f).action, Action::Nothing(Why::LiveWork));
    f.live = Live {
        chat_turn: true,
        ..Default::default()
    };
    assert_eq!(plan(&episode(), &f).action, Action::Nothing(Why::LiveWork));
}

#[test]
fn helpers_finishing_at_one_in_the_morning_give_one_wrap_and_one_ask() {
    let f = facts(at(1, 0));
    let step = plan(&episode(), &f);
    assert_eq!(step.action, Action::Wrap);
    assert_eq!(step.next.state, State::Waking);
    assert_eq!((step.next.hash.as_str(), step.next.wraps), ("h1", 1));
    // The same state never wakes the model twice, even once the turn is lost.
    let mut idle = step.next.clone();
    idle.state = State::Idle;
    assert_eq!(plan(&idle, &f).action, Action::Nothing(Why::SameState));
    // The turn ends asking the owner something: try 1 was its own notice, which quiet hours
    // dropped. Try 2 waits for the morning.
    let asked = after_wrap(&step.next, at(1, 2), Some("m1".into()), false, sleep());
    assert_eq!(asked.state, State::NeedsOwner);
    assert_eq!((asked.tries, asked.next_try_at), (1, at(7, 0)));
    // Sleeping: nothing at 03:00.
    assert_eq!(
        plan(&asked, &facts(at(3, 0))).action,
        Action::Nothing(Why::LadderWaiting)
    );
    // 07:00: try 2. Try 3 was due at 03:30, so it waits for the morning and for the gap: 07:30.
    let second = plan(&asked, &facts(at(7, 0)));
    assert_eq!(
        second.action,
        Action::Outreach {
            try_n: 2,
            buzz_in_sleep: false
        }
    );
    assert_eq!(second.next.next_try_at, at(7, 30));
    assert_eq!(
        plan(&second.next, &facts(at(7, 10))).action,
        Action::Nothing(Why::LadderWaiting)
    );
    let third = plan(&second.next, &facts(at(7, 30)));
    assert_eq!(
        third.action,
        Action::Outreach {
            try_n: 3,
            buzz_in_sleep: false
        }
    );
    // Three tries and no sign: quiet.
    assert_eq!(third.next.state, State::Dormant);
    assert_eq!(
        plan(&third.next, &facts(at(12, 0))).action,
        Action::Nothing(Why::Dormant)
    );
}

#[test]
fn an_ask_in_the_daytime_climbs_the_ladder_at_30_minutes_and_two_hours() {
    let wrapped = plan(&episode(), &facts(at(10, 0)));
    assert_eq!(wrapped.action, Action::Wrap);
    let asked = after_wrap(&wrapped.next, at(10, 0), Some("m1".into()), false, sleep());
    assert_eq!(asked.next_try_at, at(10, 30));
    let second = plan(&asked, &facts(at(10, 30)));
    assert!(matches!(second.action, Action::Outreach { try_n: 2, .. }));
    // 2 hours after the second was due.
    assert_eq!(second.next.next_try_at, at(12, 30));
    let third = plan(&second.next, &facts(at(12, 30)));
    assert!(matches!(third.action, Action::Outreach { try_n: 3, .. }));
}

#[test]
fn a_try_that_falls_in_sleep_hours_is_moved_and_does_not_count() {
    // Try 2 would be due at 21:30.
    let mut ep = episode();
    ep.state = State::NeedsOwner;
    ep.tries = 1;
    ep.try_due = at(21, 30);
    ep.next_try_at = at(21, 30);
    assert_eq!(
        plan(&ep, &facts(at(21, 40))).action,
        Action::Nothing(Why::Sleeping)
    );
    assert_eq!(ep.tries, 1);
}

#[test]
fn only_an_urgent_ask_may_buzz_once_in_sleep_hours() {
    let mut ep = episode();
    ep.state = State::NeedsOwner;
    ep.tries = 1;
    ep.urgent = true;
    ep.next_try_at = at(2, 0);
    ep.try_due = at(2, 0);
    let step = plan(&ep, &facts(at(2, 0)));
    assert_eq!(
        step.action,
        Action::Outreach {
            try_n: 2,
            buzz_in_sleep: true
        }
    );
    // Once: the third try (tries is 2 now) waits like any other.
    let again = plan(&step.next, &facts(at(5, 0)));
    assert_eq!(again.action, Action::Nothing(Why::LadderWaiting));
}

#[test]
fn a_return_after_dormant_posts_one_card_and_a_return_while_asked_just_resets() {
    let mut ep = episode();
    ep.state = State::Dormant;
    ep.hash = "h1".into();
    let mut f = facts(at(9, 0));
    f.owner_last_seen = Some(at(8, 55));
    let back = plan(&ep, &f);
    assert_eq!(back.action, Action::Return);
    assert_eq!(back.next.state, State::Idle);
    assert_eq!(back.next.owner_seen_at, at(8, 55));
    assert_eq!(back.next.hash, "h1");
    // The same state stays quiet after the return, and the card is not shown twice.
    f.now = at(9, 30);
    f.owner_last_seen = Some(at(8, 55));
    // Away again, with the state the card already covered: quiet.
    assert_eq!(plan(&back.next, &f).action, Action::Nothing(Why::SameState));
    // An owner who comes back while asked ends the ladder with no card.
    let mut asked = episode();
    asked.state = State::NeedsOwner;
    asked.tries = 1;
    let mut f2 = facts(at(10, 0));
    f2.owner_last_seen = Some(at(9, 59));
    let step = plan(&asked, &f2);
    assert_eq!(step.action, Action::Nothing(Why::OwnerHere));
    assert_eq!(step.next.state, State::Idle);
}

#[test]
fn a_wrap_with_nothing_to_say_may_run_again_when_the_state_changes_up_to_the_cap() {
    let mut ep = episode();
    let mut now = at(22, 0);
    for round in 1..=MAX_WRAPS {
        let mut f = facts(now);
        f.hash = format!("h{round}");
        let step = plan(&ep, &f);
        assert_eq!(step.action, Action::Wrap, "round {round}");
        ep = after_wrap(&step.next, now + 60, None, false, sleep());
        assert_eq!(ep.state, State::Idle);
        now += HOUR;
    }
    let mut f = facts(now);
    f.hash = "h-new".into();
    assert_eq!(plan(&ep, &f).action, Action::Nothing(Why::WrapCap));
}

#[test]
fn a_blocked_lane_waits_for_its_reset_instead_of_waking_the_model() {
    let mut f = facts(at(22, 0));
    f.lane_free_at = Some(at(22, 0) + 3 * HOUR);
    let step = plan(&episode(), &f);
    assert_eq!(step.action, Action::Nothing(Why::WaitingForLane));
    assert_eq!(step.next.next_wake_at, f.lane_free_at.unwrap());
    // Once the window reset, the wrap runs.
    let mut later = facts(at(22, 0) + 3 * HOUR + 300);
    later.lane_free_at = Some(at(22, 0) + 3 * HOUR);
    assert_eq!(plan(&step.next, &later).action, Action::Wrap);
}

#[test]
fn a_wrap_turn_that_never_reported_back_is_given_up_on() {
    let step = plan(&episode(), &facts(at(22, 0)));
    let waking = step.next;
    assert_eq!(
        plan(&waking, &facts(at(22, 5))).action,
        Action::Nothing(Why::Waking)
    );
    let lost = plan(&waking, &facts(at(22, 16)));
    assert_eq!(lost.next.state, State::Idle);
}

#[test]
fn an_unseen_owner_counts_as_away() {
    let mut f = facts(at(22, 0));
    f.owner_last_seen = None;
    let ep = Episode::fresh(0, "");
    assert_eq!(plan(&ep, &f).action, Action::Wrap);
}
