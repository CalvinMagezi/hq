use super::super::{Asks, CharterFacts, Live, Open, Sleep};
use super::*;

const HOUR: i64 = 3600;
/// 2026-12-19 00:00 UTC. The owner's clock is UTC here, so the numbers read as they are.
const DAY: i64 = 1_797_638_400;

fn at(h: i64, m: i64) -> i64 {
    DAY + h * HOUR + m * 60
}

fn facts(now: i64) -> Facts {
    Facts {
        now,
        owner_last_seen: Some(at(8, 0)),
        looking: false,
        sleep: Sleep::parse("21:00-07:00", 0),
        live: Live::default(),
        open: Open {
            review: 40,
            finished_unseen: 1,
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
    Episode::fresh(at(8, 0), "h1")
}

fn action(f: &Facts) -> Action {
    plan(&episode(), f).action
}

#[test]
fn finished_work_is_told_once_nothing_runs_and_the_owner_is_away() {
    let f = facts(at(14, 0));
    let step = plan(&episode(), &f);
    assert_eq!(step.action, Action::Wrap);
    assert_eq!(step.next.state, State::Waking);
    let mut running = f.clone();
    running.live.helpers = 1;
    assert_eq!(action(&running), Action::Nothing(Why::LiveWork));
    let mut here = f.clone();
    here.looking = true;
    assert_eq!(action(&here), Action::Nothing(Why::OwnerHere));
    assert_eq!(
        action(&facts(at(8, 10))),
        Action::Nothing(Why::OwnerHere),
        "ten minutes is not away"
    );
}

#[test]
fn work_that_only_waits_is_never_a_message_of_its_own() {
    let mut f = facts(at(14, 0));
    f.open.finished_unseen = 0;
    f.hash = "changed".into();
    assert_eq!(action(&f), Action::Nothing(Why::LeftForSummary));
}

#[test]
fn a_waiting_card_is_not_repeated_and_does_not_hold_up_done() {
    let mut f = facts(at(14, 0));
    f.asks = Asks {
        waiting: 2,
        oldest: at(9, 0),
        ..Default::default()
    };
    assert_eq!(action(&f), Action::Wrap);
    f.open.finished_unseen = 0;
    for h in 9..20 {
        f.now = at(h, 0);
        assert!(matches!(action(&f), Action::Nothing(_)), "{h}:00");
    }
}

#[test]
fn a_ladder_or_a_dormant_stretch_from_the_cards_ends_without_a_push() {
    let mut f = facts(at(14, 0));
    f.open.finished_unseen = 0;
    for state in [State::NeedsOwner, State::Dormant] {
        let mut ep = episode();
        ep.state = state;
        ep.tries = 1;
        let step = plan(&ep, &f);
        assert!(matches!(step.action, Action::Nothing(_)));
        assert_eq!((step.next.state, step.next.tries), (State::Idle, 0));
        // And the owner coming back raises no card.
        f.owner_last_seen = Some(at(13, 59));
        assert_eq!(plan(&ep, &f).action, Action::Nothing(Why::OwnerHere));
        f.owner_last_seen = Some(at(8, 0));
    }
}

#[test]
fn a_reversible_default_is_taken_as_late_as_before_and_not_every_pass() {
    let mut f = facts(at(9, 0));
    f.open.finished_unseen = 0;
    f.asks = Asks {
        waiting: 1,
        oldest: at(9, 0),
        defaults: 1,
        newest_default: at(9, 0),
    };
    // 9:00, then the times a second and a third try used to go out, then the grace.
    f.now = at(11, 59);
    assert!(matches!(action(&f), Action::Nothing(_)));
    f.now = at(12, 0);
    let step = plan(&episode(), &f);
    assert_eq!(step.action, Action::TakeDefaults);
    f.now = at(12, 5);
    assert!(matches!(plan(&step.next, &f).action, Action::Nothing(_)));
}

#[test]
fn the_summary_comes_whether_or_not_the_owner_is_here_but_never_over_a_reply() {
    let mut f = facts(at(8, 5));
    f.daily = Daily::Due;
    f.looking = true;
    let step = plan(&episode(), &f);
    assert_eq!(step.action, Action::Daily { plain: false });
    assert_eq!(step.next.state, State::Waking);
    f.live.chat_turn = true;
    assert!(matches!(action(&f), Action::Nothing(_)));
    // Helpers at work do not hold it.
    f.live = Live {
        helpers: 3,
        ..Default::default()
    };
    assert_eq!(action(&f), Action::Daily { plain: false });
}

#[test]
fn with_no_lane_free_or_a_lost_turn_the_summary_is_the_counts() {
    let mut f = facts(at(8, 5));
    f.daily = Daily::Due;
    f.lane_free_at = Some(at(20, 0));
    let step = plan(&episode(), &f);
    assert_eq!(step.action, Action::Daily { plain: true });
    assert_eq!(step.next.state, State::Idle);
    f.lane_free_at = None;
    f.daily = Daily::Plain;
    assert_eq!(action(&f), Action::Daily { plain: true });
}

#[test]
fn what_finished_at_night_waits_for_the_morning_summary() {
    let mut f = facts(at(22, 0));
    assert_eq!(action(&f), Action::Nothing(Why::Sleeping));
    f.now = at(24 + 7, 5);
    f.daily = Daily::Soon;
    assert_eq!(action(&f), Action::Nothing(Why::LeftForSummary));
    // No summary comes today: then it is told by itself.
    f.daily = Daily::No;
    assert_eq!(action(&f), Action::Wrap);
}

#[test]
fn a_walk_away_is_silent_even_for_the_summary() {
    let mut f = facts(at(14, 0));
    f.walk_away = true;
    f.daily = Daily::Due;
    assert_eq!(action(&f), Action::Nothing(Why::WalkAway));
    // A charter's work still goes on under it.
    f.hash = "h2".into();
    f.charter = Some(CharterFacts {
        no_progress_turns: 2,
        wake_at: 0,
    });
    assert_eq!(action(&f), Action::Continue);
}

#[test]
fn done_has_a_ceiling_for_one_away_stretch() {
    let mut ep = episode();
    ep.wraps = MAX_DONE;
    assert_eq!(
        plan(&ep, &facts(at(14, 0))).action,
        Action::Nothing(Why::WrapCap)
    );
}
