//! Evaluation of the pulse over simulated days (brief W8). Each scenario ticks the planner once a
//! minute for a day on a fake clock, the way the session driver does, and tallies what it would
//! have cost: model calls (wrap turns), pushes, rows written and cards. The assertions are the
//! budgets the brief promised; run with `--nocapture` to read the table.
//!
//! The planner is pure, so this measures decisions, not delivery: a push here is one `Outreach`
//! (one frame and one web push in the server). Nothing here proves a phone showed anything.

use super::*;

const MIN: i64 = 60;
const HOUR: i64 = 3600;
const OFFSET: i64 = 3 * HOUR;
/// 2026-12-19 00:00 UTC.
const DAY: i64 = 1_797_638_400;

fn at(h: i64, m: i64) -> i64 {
    DAY - OFFSET + h * HOUR + m * MIN
}

/// Things that happen at a moment: the owner comes back, helpers finish.
type Events = Vec<(i64, fn(&mut World))>;

#[derive(Default, Debug)]
struct Tally {
    ticks: u32,
    model_calls: u32,
    pushes: u32,
    pushes_in_sleep: u32,
    writes: u32,
    returns: u32,
    defaults: u32,
    tracked: u32,
}

/// What the world looks like at one tick, and what happens when the pulse acts.
struct World {
    /// The owner's newest sign; moves when the scenario says they came back.
    seen: i64,
    live: bool,
    open: u32,
    waiting_asks: u32,
    ask_defaults: u32,
    ask_created: i64,
    /// A wrap turn that ends asking something (a question on a card) or with `NO_REPLY`.
    wrap_asks: bool,
    wrap_takes: i64,
    hash: u32,
}

fn run(mut w: World, from: i64, to: i64, mut events: Events, ep: Episode) -> (Tally, Episode) {
    let sleep = Sleep::parse("21:00-07:00", OFFSET);
    let mut t = Tally::default();
    let mut ep = ep;
    let mut wrap_ends: Option<i64> = None;
    let mut now = from;
    events.sort_by_key(|e| e.0);
    let mut next_event = 0;
    while now < to {
        while next_event < events.len() && events[next_event].0 <= now {
            (events[next_event].1)(&mut w);
            next_event += 1;
        }
        t.ticks += 1;
        // A wrap turn that ended settles first, as the runner does.
        if let Some(end) = wrap_ends
            && now >= end
        {
            wrap_ends = None;
            let asked = w.wrap_asks.then(|| "m1".to_string());
            let was_waking = ep.state == State::Waking;
            if was_waking {
                let before = ep.clone();
                ep = after_wrap(&ep, now, asked, false, sleep);
                if ep != before {
                    t.writes += 1;
                }
            }
        }
        let facts = Facts {
            now,
            owner_last_seen: Some(w.seen),
            looking: false,
            sleep,
            live: Live {
                helpers: u32::from(w.live),
                ..Default::default()
            },
            open: Open {
                review: w.open,
                ..Default::default()
            },
            asks: Asks {
                waiting: w.waiting_asks,
                oldest: w.ask_created,
                defaults: w.ask_defaults,
                newest_default: w.ask_created,
            },
            hash: format!("h{}", w.hash),
            progress_hash: "p".into(),
            lane_free_at: None,
            charter: None,
            daily: Daily::No,
            walk_away: false,
        };
        let step = plan(&ep, &facts);
        match step.action {
            Action::Wrap | Action::Continue => {
                t.model_calls += 1;
                wrap_ends = Some(now + w.wrap_takes);
            }
            Action::Outreach { .. } => {
                t.pushes += 1;
                if sleep.is_some_and(|s| s.contains(now)) {
                    t.pushes_in_sleep += 1;
                }
            }
            Action::Return => t.returns += 1,
            Action::TakeDefaults => {
                t.defaults += 1;
                w.waiting_asks = 0;
            }
            Action::Track => t.tracked += 1,
            Action::Nothing(_) | Action::Daily { .. } => {}
        }
        // The runner saves only when the row changed.
        let mut saved = step.next.clone();
        saved.silent_rule = ep.silent_rule.clone();
        if saved != ep || step.action != Action::Nothing(Why::OwnerHere) && step.next != ep {
            t.writes += 1;
        }
        ep = step.next;
        now += MIN;
    }
    (t, ep)
}

fn world() -> World {
    World {
        seen: at(18, 0) - 24 * HOUR,
        live: false,
        open: 0,
        waiting_asks: 0,
        ask_defaults: 0,
        ask_created: 0,
        wrap_asks: true,
        wrap_takes: 5 * MIN,
        hash: 1,
    }
}

fn show(name: &str, t: &Tally) {
    println!(
        "{name:<46} ticks {:>4}  model {:>2}  pushes {:>2} (sleep {})  writes {:>2}  cards {}  defaults {}",
        t.ticks, t.model_calls, t.pushes, t.pushes_in_sleep, t.writes, t.returns, t.defaults
    );
}

#[test]
fn a_quiet_day_costs_nothing_but_one_row() {
    let (t, ep) = run(
        world(),
        at(0, 0),
        at(0, 0) + 24 * HOUR,
        vec![],
        Episode::fresh(world().seen, ""),
    );
    show("quiet day, owner away, no work", &t);
    assert_eq!((t.model_calls, t.pushes, t.returns), (0, 0, 0));
    assert!(
        t.writes <= 1,
        "one row for the reason, then nothing: {}",
        t.writes
    );
    assert_eq!(ep.state, State::Idle);
}

#[test]
fn helpers_finishing_at_one_at_night_cost_one_model_call_and_no_sleep_pushes() {
    let mut w = world();
    w.open = 2;
    w.live = true;
    let events: Events = vec![
        (at(1, 0), |w| {
            w.live = false;
            w.hash = 2;
        }),
        // The owner wakes and looks at 07:20.
        (at(7, 20), |w| w.seen = at(7, 20)),
    ];
    let (t, _) = run(
        w,
        at(0, 30),
        at(10, 0),
        events,
        Episode::fresh(at(18, 0) - 24 * HOUR, ""),
    );
    show("helpers done 01:00, owner up 07:20", &t);
    assert_eq!(
        t.model_calls, 1,
        "one wrap, never a second for the same state"
    );
    assert_eq!(t.pushes_in_sleep, 0, "nothing buzzes while he sleeps");
    assert!(
        t.pushes <= 1,
        "try 2 at 07:00 only, try 3 never came: {}",
        t.pushes
    );
}

#[test]
fn an_unanswered_ask_in_the_day_makes_two_repeats_and_then_goes_quiet() {
    let mut w = world();
    w.open = 1;
    w.live = true;
    let events: Events = vec![(at(13, 0), |w| {
        w.live = false;
        w.hash = 2;
    })];
    // Owner last seen 08:00 and gone for the day.
    w.seen = at(8, 0);
    let (t, ep) = run(
        w,
        at(12, 0),
        at(20, 0),
        events,
        Episode::fresh(at(8, 0), ""),
    );
    show("ask at 13:05, owner away until evening", &t);
    assert_eq!(t.model_calls, 1);
    assert_eq!(t.pushes, 2, "try 1 was the wrap turn's own notice");
    assert_eq!(ep.state, State::Dormant);
}

#[test]
fn an_answer_ten_minutes_in_ends_the_ladder_with_no_repeats() {
    let mut w = world();
    w.open = 1;
    w.seen = at(8, 0);
    w.hash = 2;
    let events: Events = vec![(at(12, 25), |w| w.seen = at(12, 25))];
    let (t, ep) = run(
        w,
        at(12, 0),
        at(20, 0),
        events,
        Episode::fresh(at(8, 0), ""),
    );
    show("answered 20 min after the ask", &t);
    assert_eq!(t.pushes, 0);
    assert_eq!(t.model_calls, 1);
    assert_eq!(ep.state, State::Idle);
}

#[test]
fn a_question_card_with_a_default_costs_two_pushes_and_one_default() {
    let mut w = world();
    w.waiting_asks = 1;
    w.ask_defaults = 1;
    w.ask_created = at(14, 0);
    w.seen = at(13, 30);
    let (t, ep) = run(
        w,
        at(14, 0),
        at(23, 0),
        vec![],
        Episode::fresh(at(13, 30), ""),
    );
    show("question card with default, owner away", &t);
    assert_eq!(t.model_calls, 0, "no wrap turn for a card");
    assert_eq!(t.pushes, 2);
    assert_eq!(t.defaults, 1);
    assert_eq!(t.pushes_in_sleep, 0);
    assert_eq!(ep.state, State::Dormant);
}

#[test]
fn a_question_card_at_two_in_the_morning_waits_for_the_morning() {
    let mut w = world();
    w.waiting_asks = 1;
    w.ask_created = at(2, 0);
    w.seen = at(1, 0);
    let (t, _) = run(w, at(2, 0), at(12, 0), vec![], Episode::fresh(at(1, 0), ""));
    show("question card 02:00, owner asleep all night", &t);
    assert_eq!(t.pushes_in_sleep, 0);
    assert_eq!(t.pushes, 2, "07:30 and 09:30, counted from the morning");
}

#[test]
fn coming_back_after_a_dormant_stretch_gives_exactly_one_card() {
    let mut w = world();
    w.open = 1;
    w.seen = at(8, 0);
    w.hash = 2;
    let events: Events = vec![(at(21, 0), |w| w.seen = at(21, 0))];
    let (t, _) = run(
        w,
        at(12, 0),
        at(22, 0),
        events,
        Episode::fresh(at(8, 0), ""),
    );
    show("owner back at 21:00 after a dormant stretch", &t);
    assert_eq!(t.returns, 1);
}
