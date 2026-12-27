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
        asks: Asks::default(),
        hash: "h1".into(),
        progress_hash: "p1".into(),
        lane_free_at: None,
        charter: None,
        daily: Daily::No,
        walk_away: false,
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

fn with_ask(mut f: Facts, created: i64, defaults: u32) -> Facts {
    f.asks = Asks {
        waiting: 1,
        oldest: created,
        defaults,
        newest_default: if defaults > 0 { created } else { 0 },
    };
    f
}

#[test]
fn a_waiting_ask_card_starts_the_ladder_even_with_helpers_running() {
    let mut f = with_ask(facts(at(15, 0)), at(14, 0), 0);
    f.live.helpers = 2;
    f.open = Open::default();
    let step = plan(&episode(), &f);
    assert_eq!(step.action, Action::Track);
    assert_eq!(step.next.state, State::NeedsOwner);
    assert_eq!(step.next.tries, 1);
    // The card's own push at 14:00 was try 1; try 2 is due 30 minutes later.
    assert_eq!(step.next.try_due, at(14, 30));
    assert_eq!(step.next.next_try_at, at(14, 30));
    // It is due at 14:30, not before.
    let early = with_ask(facts(at(14, 20)), at(14, 0), 0);
    assert_eq!(
        plan(&step.next, &early).action,
        Action::Nothing(Why::LadderWaiting)
    );
    let second = plan(&step.next, &with_ask(facts(at(14, 31)), at(14, 0), 0));
    assert!(matches!(second.action, Action::Outreach { try_n: 2, .. }));
    let third = plan(&second.next, &with_ask(facts(at(16, 31)), at(14, 0), 0));
    assert!(matches!(third.action, Action::Outreach { try_n: 3, .. }));
    assert_eq!(third.next.state, State::Dormant);
    assert_eq!(third.next.next_wake_at, 0, "no default, no grace");
}

#[test]
fn an_ask_put_in_sleep_hours_counts_from_the_morning() {
    let step = plan(&episode(), &with_ask(facts(at(2, 0)), at(1, 0), 0));
    assert_eq!(step.action, Action::Track);
    // Its push went out at 07:00, so try 2 is 07:30, not 01:30 (which would sleep anyway).
    assert_eq!(step.next.try_due, at(7, 30));
    let at_seven = plan(&step.next, &with_ask(facts(at(7, 10)), at(1, 0), 0));
    assert_eq!(at_seven.action, Action::Nothing(Why::LadderWaiting));
    let later = plan(&step.next, &with_ask(facts(at(7, 31)), at(1, 0), 0));
    assert!(matches!(later.action, Action::Outreach { try_n: 2, .. }));
}

#[test]
fn an_answered_or_snoozed_ask_ends_the_ladder() {
    let step = plan(&episode(), &with_ask(facts(at(15, 0)), at(14, 0), 0));
    let mut gone = facts(at(15, 0));
    gone.open = Open::default();
    let ended = plan(&step.next, &gone);
    assert_eq!(ended.action, Action::Nothing(Why::NoOpenWork));
    assert_eq!(ended.next.state, State::Idle);
    assert_eq!(ended.next.tries, 0);
}

#[test]
fn a_reversible_default_is_taken_half_an_hour_after_the_last_try() {
    let mut ep = plan(&episode(), &with_ask(facts(at(14, 1)), at(14, 0), 1)).next;
    let second = plan(&ep, &with_ask(facts(at(14, 31)), at(14, 0), 1));
    ep = second.next;
    let third = plan(&ep, &with_ask(facts(at(16, 31)), at(14, 0), 1));
    assert_eq!(third.next.state, State::Dormant);
    assert_eq!(third.next.next_wake_at, at(16, 31) + DEFAULT_GRACE_SECS);
    // Dormant and not yet due: quiet.
    let wait = plan(&third.next, &with_ask(facts(at(16, 50)), at(14, 0), 1));
    assert_eq!(wait.action, Action::Nothing(Why::Dormant));
    // Due: take it once, then stay dormant.
    let take = plan(&third.next, &with_ask(facts(at(17, 2)), at(14, 0), 1));
    assert_eq!(take.action, Action::TakeDefaults);
    assert_eq!(take.next.next_wake_at, 0);
    assert_eq!(take.next.state, State::Dormant);
    let after = plan(&take.next, &with_ask(facts(at(17, 40)), at(14, 0), 1));
    assert_eq!(after.action, Action::Nothing(Why::Dormant));
}

#[test]
fn an_ask_without_a_default_stays_waiting_when_dormant() {
    let ep = plan(&episode(), &with_ask(facts(at(14, 1)), at(14, 0), 0)).next;
    let second = plan(&ep, &with_ask(facts(at(14, 31)), at(14, 0), 0)).next;
    let third = plan(&second, &with_ask(facts(at(16, 31)), at(14, 0), 0)).next;
    let later = plan(&third, &with_ask(facts(at(20, 0)), at(14, 0), 0));
    assert_eq!(later.action, Action::Nothing(Why::Dormant));
}

// --- charters: carry the work on ------------------------------------------------------------

fn chartered(mut f: Facts, no_progress_turns: u32, wake_at: i64) -> Facts {
    f.charter = Some(CharterFacts {
        no_progress_turns,
        wake_at,
    });
    f
}

#[test]
fn a_charter_turns_the_wrap_into_a_continue_turn_and_nothing_else_changes() {
    let f = chartered(facts(at(22, 0)), 3, 0);
    let step = plan(&episode(), &f);
    assert_eq!(step.action, Action::Continue);
    assert_eq!(step.next.state, State::Waking);
    assert_eq!(step.next.wraps, 1);
    assert_eq!(step.next.hash, "h1");
    // The same rules as a wrap: live work, an owner who is here, an unchanged state and a waiting
    // ask all keep it quiet or come first.
    let mut live = f.clone();
    live.live.helpers = 1;
    assert_eq!(
        plan(&episode(), &live).action,
        Action::Nothing(Why::LiveWork)
    );
    let here = chartered(facts(seen() + 60), 3, 0);
    assert_eq!(
        plan(&episode(), &here).action,
        Action::Nothing(Why::OwnerHere)
    );
    let mut same = step.next.clone();
    same.state = State::Idle;
    assert_eq!(plan(&same, &f).action, Action::Nothing(Why::SameState));
    let asked = with_ask(f.clone(), at(21, 0), 0);
    assert_eq!(plan(&episode(), &asked).action, Action::Track);
    let mut nothing_open = f;
    nothing_open.open = Open::default();
    assert_eq!(
        plan(&episode(), &nothing_open).action,
        Action::Nothing(Why::NoOpenWork)
    );
}

#[test]
fn continue_turns_stop_after_the_charters_turns_without_progress_and_start_over_when_work_moves() {
    let mut ep = episode();
    let mut f = chartered(facts(at(22, 0)), 2, 0);
    // Two turns that change nothing: the work is the same, only other state moved.
    for round in 1..=2u32 {
        f.hash = format!("h{round}");
        let step = plan(&ep, &f);
        assert_eq!(step.action, Action::Continue, "round {round}");
        ep = step.next;
        ep.state = State::Idle;
        ep.wraps = round;
    }
    f.hash = "h3".into();
    let step = plan(&ep, &f);
    assert_eq!(step.action, Action::Nothing(Why::WrapCap));
    // A commit, a task or a helper moved: the count starts over.
    f.progress_hash = "p2".into();
    let step = plan(&ep, &f);
    assert_eq!(step.action, Action::Continue);
    assert_eq!(step.next.wraps, 1);
    assert_eq!(step.next.progress_hash, "p2");
}

#[test]
fn a_wait_for_a_lane_wakes_the_chat_when_it_ends_even_with_nothing_else_changed() {
    let wake = at(22, 0) + 3 * HOUR;
    let mut ep = episode();
    ep.hash = "h1".into();
    ep.progress_hash = "p1".into();
    let mut f = chartered(facts(at(22, 0)), 3, wake);
    f.open = Open::default();
    // Still waiting: quiet, and the moment is kept.
    let step = plan(&ep, &f);
    assert_eq!(step.action, Action::Nothing(Why::WaitingForLane));
    assert_eq!(step.next.next_wake_at, wake);
    // The reset has passed: one continue turn, though no state changed.
    let mut due = chartered(facts(wake + 60), 3, wake);
    due.open = Open::default();
    let step = plan(&ep, &due);
    assert_eq!(step.action, Action::Continue);
    assert_eq!(step.next.next_wake_at, 0);
    // The brain's own lane being out waits as a wrap does.
    due.lane_free_at = Some(wake + HOUR);
    let step = plan(&ep, &due);
    assert_eq!(step.action, Action::Nothing(Why::WaitingForLane));
    assert_eq!(step.next.next_wake_at, wake + HOUR);
}

#[test]
fn without_a_charter_nothing_continues() {
    let f = facts(at(22, 0));
    assert_eq!(plan(&episode(), &f).action, Action::Wrap);
}

#[test]
fn what_kept_it_quiet_is_said_in_counts() {
    let live = Live {
        chat_turn: false,
        helpers: 2,
        subagents: 1,
        queued: 0,
    };
    assert_eq!(live.describe(), "2 working helpers, 1 background tasks");
}
