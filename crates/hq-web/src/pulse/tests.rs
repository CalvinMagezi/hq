use super::*;
use hq_core::pulse::{Facts, Live, Open};
use hq_db::harness_sessions_registry::{self as reg, NewSession, Placement};

mod moments;

const NOW: i64 = 1_800_000_000;

/// HQ with the daily cards and the repeated asks: what these tests are about. The three moments
/// have their own (`moments`).
fn state() -> Arc<WsState> {
    use hq_db::owner_prefs::{BRIEFS_STYLE, STYLE_CARDS, set};
    let state = Arc::new(WsState::new(
        std::env::temp_dir().join(format!("hq-pulse-test-{}", uuid::Uuid::new_v4())),
        None,
    ));
    set(&state.db, BRIEFS_STYLE, STYLE_CARDS).unwrap();
    state
}

fn main_thread(state: &WsState) -> String {
    state
        .db
        .with_conn(hq_db::chat::main_thread)
        .unwrap()
        .thread_id
}

fn helper(state: &WsState, id: &str, thread: &str, status: &str) {
    state
        .db
        .with_conn(|c| {
            reg::insert(
                c,
                &NewSession {
                    id,
                    harness: "agy",
                    label: "work",
                    cwd: "/tmp",
                    mission_id: None,
                    placement: Placement {
                        host: "local",
                        agent_name: id,
                        workspace_id: "w",
                        pane_id: "w:p",
                    },
                    purpose: None,
                },
            )?;
            reg::set_owner(c, id, Some(thread))?;
            reg::set_status(c, id, status)
        })
        .unwrap();
}

fn facts(open: Open) -> Facts {
    Facts {
        now: NOW,
        owner_last_seen: Some(NOW - 6 * 3600),
        looking: false,
        sleep: None,
        live: Live::default(),
        open,
        asks: hq_core::pulse::Asks::default(),
        hash: "h".into(),
        progress_hash: "p".into(),
        lane_free_at: None,
        charter: None,
        daily: hq_core::pulse::Daily::No,
        walk_away: false,
    }
}

fn wrap_message(
    state: &WsState,
    thread: &str,
    waking_since: i64,
    text: &str,
    quick: bool,
) -> String {
    let mut meta = json!({"driver": {"mode": store::WRAP_MODE, "waking_since": waking_since}});
    if quick {
        meta["quick_replies"] = json!(["Start 023", "Review first"]);
    }
    state
        .db
        .with_conn(|c| {
            hq_db::chat::add_message_with_meta(c, thread, "assistant", text, Some(&meta))
        })
        .unwrap()
        .message_id
}

fn waking(thread_since: i64) -> Episode {
    let mut ep = Episode::fresh(NOW - 6 * 3600, "h");
    ep.state = State::Waking;
    ep.waking_since = thread_since;
    ep
}

#[test]
fn a_wrap_that_proposes_something_starts_the_ladder_and_one_that_does_not_ends_quietly() {
    let state = state();
    let thread = main_thread(&state);
    let id = wrap_message(
        &state,
        &thread,
        NOW,
        "Both PRs are green.\nQuick replies: Start 023 | Review first",
        true,
    );
    let asked = settle_wrap(&state, &thread, waking(NOW), NOW + 30, None, false);
    assert_eq!(asked.state, State::NeedsOwner);
    assert_eq!(
        (asked.tries, asked.ask_ref.as_deref()),
        (1, Some(id.as_str()))
    );
    assert_eq!(asked.next_try_at, NOW + 30 + pulse::SECOND_TRY_SECS);
    let rows = state
        .db
        .with_conn(|c| store::ledger_since(c, &thread, 0))
        .unwrap();
    assert_eq!(rows.last().unwrap().kind, store::KIND_ASKED);

    // Said something but asked for nothing: it is history in the chat, and the pulse is idle again.
    let state = self::state();
    let thread = main_thread(&state);
    wrap_message(
        &state,
        &thread,
        NOW,
        "Two helpers finished; nothing needs you.",
        false,
    );
    let quiet = settle_wrap(&state, &thread, waking(NOW), NOW + 30, None, false);
    assert_eq!((quiet.state, quiet.tries), (State::Idle, 0));

    // NO_REPLY saves nothing at all.
    let state = self::state();
    let thread = main_thread(&state);
    let quiet = settle_wrap(&state, &thread, waking(NOW), NOW + 30, None, false);
    assert_eq!(quiet.state, State::Idle);
    let rows = state
        .db
        .with_conn(|c| store::ledger_since(c, &thread, 0))
        .unwrap();
    assert_eq!(rows.last().unwrap().kind, store::KIND_QUIET_TURN);
}

#[test]
fn an_outreach_repeats_the_same_ask_as_a_notice_frame_and_goes_dormant_after_the_third() {
    let state = state();
    let thread = main_thread(&state);
    let mut ep = Episode::fresh(NOW - 6 * 3600, "h");
    ep.state = State::NeedsOwner;
    ep.tries = 2;
    ep.ask_ref = Some("msg-1".into());
    ep.next_try_at = NOW - 10;
    ep.try_due = NOW - 10;
    let f = facts(Open {
        review: 1,
        ..Default::default()
    });
    let step = pulse::plan(&ep, &f);
    assert!(matches!(step.action, Action::Outreach { try_n: 3, .. }));
    let mut rx = state.tx.subscribe();
    let (s, t, e) = (state.clone(), thread.clone(), ep.clone());
    futures_lite_block(async move { act(&s, &t, e, step, &f, None, "").await });
    let frame = rx.try_recv().expect("a notice frame");
    let reply = crate::reply_notice::reply_in(&frame).expect("the notice listener reads it");
    assert!(reply.needs);
    assert!(frame.contains("msg-1"));
    let stored = state
        .db
        .with_conn(|c| store::load(c, &thread))
        .unwrap()
        .unwrap();
    assert_eq!(stored.state, State::Dormant);
    let kinds: Vec<_> = state
        .db
        .with_conn(|c| store::ledger_since(c, &thread, 0))
        .unwrap()
        .into_iter()
        .map(|r| r.kind)
        .collect();
    assert_eq!(kinds, [store::KIND_OUTREACH, store::KIND_DORMANT]);
}

/// Runs a future to completion inside a test that is not itself async.
fn futures_lite_block<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(f)
}

#[test]
fn the_return_card_after_a_dormant_stretch_is_one_card_with_counts_only() {
    // Real time: the helper's row is stamped by the database clock.
    let now = Utc::now().timestamp();
    let state = state();
    let thread = main_thread(&state);
    helper(&state, "hs-a", &thread, reg::STATUS_EXITED);
    let mut ep = Episode::fresh(now - 24 * 3600, "h");
    ep.state = State::Dormant;
    ep.dormant_since = now - 3600;
    ep.tries = 3;
    state
        .db
        .with_conn(|c| {
            store::log(c, &thread, now - 7200, store::KIND_ASKED, "m1")?;
            store::log(c, &thread, now - 5400, store::KIND_OUTREACH, "try 2")?;
            store::log(c, &thread, now - 3600, store::KIND_OUTREACH, "try 3")?;
            store::save(c, &thread, &ep, now - 3600)
        })
        .unwrap();
    // The owner signs in again.
    let mut f = facts(Open::default());
    f.now = now;
    f.owner_last_seen = Some(now - 60);
    let step = pulse::plan(&ep, &f);
    assert_eq!(step.action, Action::Return);
    let (s, t, e) = (state.clone(), thread.clone(), ep.clone());
    futures_lite_block(async move { act(&s, &t, e, step, &f, None, "").await });
    let items: Vec<(String, String, String)> = state
        .db
        .with_conn(|c| {
            let mut stmt = c.prepare("SELECT source_task, title, body FROM value_items")?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .filter_map(|r| r.ok())
                .collect();
            Ok(rows)
        })
        .unwrap();
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].0, RETURN_SOURCE);
    assert_eq!(items[0].1, "While you were away");
    assert!(items[0].2.contains("1 helper finished"), "{}", items[0].2);
    assert!(items[0].2.contains("asked you 3 times"), "{}", items[0].2);
    let stored = state
        .db
        .with_conn(|c| store::load(c, &thread))
        .unwrap()
        .unwrap();
    assert_eq!(stored.state, State::Idle);
    assert_eq!(stored.owner_seen_at, now - 60);
}

#[tokio::test]
async fn the_first_pass_only_learns_and_a_pass_with_the_owner_here_writes_nothing() {
    let state = state();
    let thread = main_thread(&state);
    helper(&state, "hs-a", &thread, reg::STATUS_EXITED);
    pass(&state).await;
    let ep = state
        .db
        .with_conn(|c| store::load(c, &thread))
        .unwrap()
        .expect("the first pass records a baseline");
    assert_eq!(ep.state, State::Idle);
    assert!(!ep.hash.is_empty());
    // No wrap, no ledger row.
    assert!(
        state
            .db
            .with_conn(|c| store::ledger_since(c, &thread, 0))
            .unwrap()
            .is_empty()
    );

    // The owner is here now (a sign inside the away window): the next pass changes nothing.
    state
        .db
        .with_conn(|c| hq_db::owner_presence::touch(c, "phone", "message", Utc::now().timestamp()))
        .unwrap();
    pass(&state).await;
    pass(&state).await;
    let after = state
        .db
        .with_conn(|c| store::load(c, &thread))
        .unwrap()
        .unwrap();
    // The sign ended the episode once (owner_seen_at moved); nothing else did.
    assert_eq!(after.state, State::Idle);
    assert_eq!(after.wraps, 0);
}

#[test]
fn the_wrap_prompt_is_short_names_ids_and_asks_for_one_of_two_endings() {
    let state = state();
    let thread = main_thread(&state);
    helper(&state, "hs-a", &thread, reg::STATUS_EXITED);
    let ep = Episode::fresh(0, "h");
    let f = facts(Open {
        finished_unseen: 1,
        ..Default::default()
    });
    let prompt = wrap_prompt(&state, &thread, &ep, &f);
    assert!(prompt.contains("hs-a"), "{prompt}");
    assert!(prompt.contains("Quick replies:") && prompt.contains("NO_REPLY"));
    assert!(prompt.len() < 2_500, "{} bytes", prompt.len());
}

fn key_dir() {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| tempfile::tempdir().unwrap());
    // SAFETY: set once to one value before any approval is signed.
    unsafe { std::env::set_var("HQ_CONFIG_PATH", dir.path().join("config.yaml")) };
}

/// Puts a question to the owner through the real tool, in the main chat, and returns its id.
async fn put_ask(state: &Arc<WsState>, thread: &str, extra: serde_json::Value) -> String {
    use hq_agent::governance::{AskOwnerTool, OwnerApproval, TaintTracker};
    key_dir();
    let mut args = json!({
        "title": "Next for the launcher",
        "context": "Two tasks are free.",
        "wait_seconds": 0,
        "questions": [{
            "id": "next",
            "header": "Next step",
            "question": "What should HQ do next?",
            "options": [
                {"id": "a", "label": "Start 023 and 024", "recommended": true},
                {"id": "b", "label": "Review 019 first"}
            ]
        }]
    });
    for (k, v) in extra.as_object().unwrap() {
        args[k] = v.clone();
    }
    let approval = OwnerApproval::new(Arc::new(state.db.clone()), format!("web:{thread}"));
    let said = AskOwnerTool::new(approval, TaintTracker::new())
        .call(&args)
        .await
        .unwrap();
    said["ask_id"].as_str().unwrap().to_string()
}

fn quiet_off(state: &WsState) {
    hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::NOTIFY_QUIET_HOURS, "off").unwrap();
}

fn episode_of(state: &WsState, thread: &str) -> Episode {
    state
        .db
        .with_conn(|c| store::load(c, thread))
        .unwrap()
        .unwrap()
}

fn frames(rx: &mut tokio::sync::broadcast::Receiver<String>) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    while let Ok(f) = rx.try_recv() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&f) {
            out.push(v);
        }
    }
    out
}

fn card_of(state: &WsState, ask_id: &str) -> serde_json::Value {
    let item = hq_db::owner_asks::get(&state.db, ask_id)
        .unwrap()
        .unwrap()
        .item_id
        .unwrap();
    crate::notifications_api::aggregate_notifications(&state.db, None, None, 50, true)
        .unwrap()
        .notifications
        .into_iter()
        .find(|n| n.id == format!("val_{item}"))
        .expect("the ask is listed")
        .metadata
        .ask
        .expect("an ask card")
}

#[tokio::test]
async fn a_waiting_question_climbs_the_ladder_and_a_reversible_default_is_taken_at_the_end() {
    let state = state();
    quiet_off(&state);
    let thread = main_thread(&state);
    let now = Utc::now().timestamp();
    let long_ago = now - 5 * 3600;
    state
        .db
        .with_conn(|c| hq_db::owner_presence::touch(c, "phone", "message", long_ago))
        .unwrap();
    // The first pass learns; then the question arrives.
    pass(&state).await;
    let with_default = put_ask(
        &state,
        &thread,
        json!({"risk": "R0", "default_after": {"option": "a", "after": "try3"}}),
    )
    .await;
    let mut rx = state.tx.subscribe();

    // Away, a question waits: the ladder starts (the card's own push was try 1).
    pass(&state).await;
    let ep = episode_of(&state, &thread);
    assert_eq!(ep.state, State::NeedsOwner);
    assert_eq!(ep.tries, 1);
    assert!(frames(&mut rx).iter().all(|f| f["type"] != "ask_nudge"));
    assert!(card_of(&state, &with_default).get("nudge").is_none());

    // Try 2 and try 3 are the same question in fixed words, and nothing is written to the chat.
    for (n, last) in [(2u64, false), (3, true)] {
        let mut ep = episode_of(&state, &thread);
        ep.next_try_at = 0;
        state
            .db
            .with_conn(|c| store::save(c, &thread, &ep, now))
            .unwrap();
        pass(&state).await;
        let nudges: Vec<_> = frames(&mut rx)
            .into_iter()
            .filter(|f| f["type"] == "ask_nudge")
            .collect();
        assert_eq!(nudges.len(), 1, "try {n}");
        assert_eq!(nudges[0]["try"], n);
        assert_eq!(nudges[0]["last"], last);
        assert_eq!(nudges[0]["count"], 1);
        assert_eq!(nudges[0]["item_ids"].as_array().unwrap().len(), 1);
        // The card itself says how often it was repeated, for the phone that only polls.
        let card = card_of(&state, &with_default);
        assert_eq!(card["nudge"]["try"], n, "try {n}");
        assert_eq!(card["nudge"]["last"], last, "try {n}");
    }
    let dormant = episode_of(&state, &thread);
    assert_eq!(dormant.state, State::Dormant);
    assert!(
        dormant.next_wake_at > now,
        "the default waits out a grace period"
    );
    // Quiet while the grace runs.
    pass(&state).await;
    assert!(
        hq_db::owner_asks::get(&state.db, &with_default)
            .unwrap()
            .unwrap()
            .answers_json
            .is_none()
    );

    // The grace is over: HQ answers with its default, through the owner's own answer path.
    let mut due = dormant;
    due.next_wake_at = 1;
    state
        .db
        .with_conn(|c| store::save(c, &thread, &due, now))
        .unwrap();
    pass(&state).await;
    let ask = hq_db::owner_asks::get(&state.db, &with_default)
        .unwrap()
        .unwrap();
    assert_eq!(
        ask.answers_json.as_deref(),
        Some(r#"{"next":{"options":["a"],"other":null}}"#)
    );
    assert!(
        state
            .db
            .with_conn(|c| store::default_taken(c, &with_default))
            .unwrap()
    );
    let told = crate::ask_api::resume_text(&state.db, &ask.dedup_key, true).unwrap();
    assert!(told.contains("HQ took the default"), "{told}");
    assert!(told.contains("not the owner's"), "{told}");
    // And it stays dormant: no second take, no new nudge.
    assert_eq!(episode_of(&state, &thread).state, State::Dormant);
    assert_eq!(episode_of(&state, &thread).next_wake_at, 0);
}

#[tokio::test]
async fn a_question_without_a_reversible_default_is_never_answered_for_the_owner() {
    let state = state();
    quiet_off(&state);
    let thread = main_thread(&state);
    let now = Utc::now().timestamp();
    state
        .db
        .with_conn(|c| hq_db::owner_presence::touch(c, "phone", "message", now - 5 * 3600))
        .unwrap();
    pass(&state).await;
    let id = put_ask(&state, &thread, json!({})).await;
    pass(&state).await;
    let mut ep = episode_of(&state, &thread);
    // Fast-forward to the end of the ladder.
    ep.state = State::Dormant;
    ep.next_wake_at = 1;
    state
        .db
        .with_conn(|c| store::save(c, &thread, &ep, now))
        .unwrap();
    pass(&state).await;
    pass(&state).await;
    assert!(
        hq_db::owner_asks::get(&state.db, &id)
            .unwrap()
            .unwrap()
            .answers_json
            .is_none()
    );
}

#[tokio::test]
async fn answering_a_question_ends_the_ladder_and_counts_as_the_owner_being_here() {
    let state = state();
    quiet_off(&state);
    let thread = main_thread(&state);
    let now = Utc::now().timestamp();
    state
        .db
        .with_conn(|c| hq_db::owner_presence::touch(c, "phone", "message", now - 5 * 3600))
        .unwrap();
    pass(&state).await;
    let id = put_ask(&state, &thread, json!({})).await;
    pass(&state).await;
    assert_eq!(episode_of(&state, &thread).state, State::NeedsOwner);
    // The owner answers from the phone: the route notes presence and the ask is settled.
    crate::ask_api::answer(&state, &id, &json!({"next": {"options": ["b"]}}))
        .await
        .unwrap();
    state
        .db
        .with_conn(|c| hq_db::owner_presence::touch(c, "phone", "answer", Utc::now().timestamp()))
        .unwrap();
    pass(&state).await;
    assert_eq!(episode_of(&state, &thread).state, State::Idle);
}

fn charter_for(
    state: &WsState,
    thread: &str,
    classes: Option<Vec<hq_core::charter::Class>>,
) -> String {
    let c = hq_core::charter::Charter::from_fields(hq_core::charter::Fields {
        goal: "Ship the app change",
        scope: hq_core::charter::Scope {
            folders: vec!["/work/app".into()],
            ..Default::default()
        },
        classes,
        no_progress_turns: Some(2),
        ..Default::default()
    })
    .unwrap();
    hq_db::charters::create(&state.db, &format!("web:{thread}"), &c, NOW)
        .unwrap()
        .id
}

#[test]
fn the_pulse_reads_the_charter_that_covers_the_drivers_limits_and_its_wait() {
    let state = state();
    let thread = main_thread(&state);
    assert_eq!(charter_facts(&state, &thread, NOW), None);
    let id = charter_for(&state, &thread, None);
    let got = charter_facts(&state, &thread, NOW).unwrap();
    assert_eq!(got.no_progress_turns, 2);
    assert_eq!(got.wake_at, 0);
    // A wait for a lane is the wake the pulse keeps; clearing it is what a started turn does.
    hq_db::charters::note_wait(&state.db, &id, NOW + 600, "waiting").unwrap();
    assert_eq!(
        charter_facts(&state, &thread, NOW).unwrap().wake_at,
        NOW + 600
    );
    clear_charter_wait(&state, &thread, NOW);
    assert_eq!(charter_facts(&state, &thread, NOW).unwrap().wake_at, 0);
    // A charter the owner left the driver's limits out of does not carry the chat on.
    let other = main_thread(&state);
    hq_db::charters::end_scope(
        &state.db,
        &format!("web:{other}"),
        hq_core::charter::EndWhy::Stopped,
        NOW,
    )
    .unwrap();
    charter_for(&state, &other, Some(vec![hq_core::charter::Class::Publish]));
    assert_eq!(charter_facts(&state, &other, NOW), None);
}

#[test]
fn the_continue_prompt_carries_the_charter_and_ends_without_a_question() {
    let state = state();
    let thread = main_thread(&state);
    helper(&state, "hs-a", &thread, reg::STATUS_EXITED);
    charter_for(&state, &thread, None);
    let ep = Episode::fresh(0, "h");
    let f = facts(Open {
        finished_unseen: 1,
        ..Default::default()
    });
    let f = Facts { now: NOW, ..f };
    let prompt = continue_prompt(&state, &thread, &ep, &f);
    assert!(prompt.contains("hs-a"), "{prompt}");
    assert!(prompt.contains("A charter is in force"), "{prompt}");
    assert!(prompt.contains("NO_REPLY") && prompt.contains("no `Quick replies`"));
    // The wrap's own endings are gone: it must not ask, and it may start work.
    assert!(!prompt.contains("do not start new work"), "{prompt}");
    assert!(prompt.len() < 4_500, "{} bytes", prompt.len());
}
