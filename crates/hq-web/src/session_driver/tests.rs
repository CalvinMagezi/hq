use super::*;

fn row(drive: bool) -> HarnessSessionRow {
    HarnessSessionRow {
        id: "hs-1".into(),
        harness: "claude-code".into(),
        label: "auth".into(),
        host: "laptop".into(),
        agent_name: "hs-1".into(),
        workspace_id: None,
        pane_id: None,
        cwd: "/repo".into(),
        status: "running".into(),
        resume_token: None,
        mission_id: None,
        created_at: String::new(),
        updated_at: String::new(),
        owner_thread: Some("th-1".into()),
        drive,
        pm_wake: None,
        last_driven_at: None,
        last_agent_status: None,
        last_seen_at: None,
        goal: Some(GOAL.into()),
        done_criteria: Some(DONE.into()),
        keys_sent: 0,
        origin: "user".into(),
        dismissals: 0,
        last_dismiss_tail: None,
        nudges_sent: 0,
        last_wake_nudges: None,
        no_progress_streak: 0,
        progress_mark: None,
        drive_off_reason: None,
        parent_session_id: None,
        spawn_depth: 0,
        purpose: "code".into(),
        model: None,
    }
}

const GOAL: &str = "Add rate limiting to the login endpoint";
const DONE: &str = "Login returns 429 after 5 failed attempts and cargo test passes";

fn test_state() -> Arc<WsState> {
    Arc::new(WsState::new(
        std::env::temp_dir().join(format!("hq-driver-test-{}", uuid::Uuid::new_v4())),
        None,
    ))
}

/// A chat watching session `hs-w`, which has a `blocked` wake pending.
fn watched_with_wake(state: &WsState) -> String {
    let thread = state
        .db
        .with_conn(|c| Ok(hq_db::chat::create_thread(c, "Work", "user", "user")?.thread_id))
        .unwrap();
    state
        .db
        .with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id: "hs-w",
                    harness: "pi",
                    label: "",
                    cwd: "/repo",
                    mission_id: None,
                    placement: registry::Placement {
                        host: "laptop",
                        agent_name: "hs-w",
                        workspace_id: "w1",
                        pane_id: "w1:p1",
                    },
                    purpose: None,
                },
            )?;
            registry::set_owner(c, "hs-w", Some(&thread))?;
            registry::set_wake(c, "hs-w", "blocked")?;
            Ok(())
        })
        .unwrap();
    thread
}

fn messages(state: &WsState, thread: &str) -> Vec<hq_db::chat::ChatMessage> {
    state
        .db
        .with_conn(|c| hq_db::chat::get_messages(c, thread, 100))
        .unwrap()
}

#[tokio::test]
async fn a_driven_session_over_its_daily_cap_gets_updates_instead_of_turns() {
    let state = test_state();
    let thread = watched_with_wake(&state);
    state
        .db
        .with_conn(|c| {
            registry::set_goal(c, "hs-w", Some(GOAL), Some(DONE), registry::ACTOR_USER)?;
            registry::set_drive(c, "hs-w", true)
        })
        .unwrap();
    let drove = json!({"driver": {"session_id": "hs-w", "reason": "finished", "mode": "drive"}});
    for _ in 0..pace::RUNAWAY_TURNS_PER_DAY {
        crate::ws::post_assistant_message(&state, &thread, "sent the next step", &drove);
    }
    assert_eq!(
        drive_turns_today(&state, "hs-w"),
        pace::RUNAWAY_TURNS_PER_DAY
    );
    assert_eq!(drive_turns_today(&state, "hs-other"), 0);

    drive_due(&state).await;

    let last = messages(&state, &thread).pop().unwrap();
    assert!(last.content.contains("Drive is paused"), "{}", last.content);
    assert!(
        state.active_chat_turns.read().await.is_empty(),
        "no driver turn was started"
    );
}

#[tokio::test]
async fn a_wake_for_a_chat_a_read_only_ask_owns_is_dropped_with_one_notice_not_requeued() {
    let state = test_state();
    let thread = watched_with_wake(&state);
    state
        .db
        .with_conn(|c| {
            registry::set_goal(c, "hs-w", Some(GOAL), Some(DONE), registry::ACTOR_USER)?;
            registry::set_drive(c, "hs-w", true)?;
            hq_db::ask_requests::open(
                c,
                &hq_db::ask_requests::NewAsk {
                    thread: hq_db::ask_requests::ThreadTarget::Existing(&thread),
                    external_id: None,
                    scope: "handoff",
                    mode: "read_only",
                    caller: "c",
                    fingerprint: "f",
                },
            )?;
            Ok(())
        })
        .unwrap();

    drive_due(&state).await;
    drive_due(&state).await;

    let notes = messages(&state, &thread);
    assert_eq!(notes.len(), 1, "one notice, and the wake did not come back");
    assert!(
        notes[0].content.contains("read-only question"),
        "{}",
        notes[0].content
    );
    assert!(
        state.active_chat_turns.read().await.is_empty(),
        "no driver turn was started"
    );
    let row = state
        .db
        .with_conn(|c| registry::get(c, "hs-w"))
        .unwrap()
        .unwrap();
    assert!(
        row.pm_wake.is_none(),
        "the wake is dropped, not handed back"
    );
}

#[tokio::test]
async fn an_archived_chat_lets_go_of_its_sessions() {
    let state = test_state();
    let thread = watched_with_wake(&state);
    state
        .db
        .with_conn(|c| hq_db::chat::archive_thread(c, &thread))
        .unwrap();

    drive_due(&state).await;

    assert!(messages(&state, &thread).is_empty());
    let row = state
        .db
        .with_conn(|c| registry::get(c, "hs-w"))
        .unwrap()
        .unwrap();
    assert!(
        row.owner_thread.is_none(),
        "its events go back to the relay"
    );
}

#[tokio::test]
async fn a_watched_session_wake_posts_one_update_into_its_chat() {
    let state = test_state();
    let thread = watched_with_wake(&state);

    drive_due(&state).await;
    drive_due(&state).await;

    let messages = state
        .db
        .with_conn(|c| hq_db::chat::get_messages(c, &thread, 10))
        .unwrap();
    assert_eq!(messages.len(), 1, "one update, the wake is claimed once");
    assert!(
        messages[0].content.contains("Needs you")
            && messages[0].content.contains("waiting at a prompt"),
        "{}",
        messages[0].content
    );
    let row = state
        .db
        .with_conn(|c| registry::get(c, "hs-w"))
        .unwrap()
        .unwrap();
    assert!(row.pm_wake.is_none());
    // The post says which piece of work it is about, for the app to group it (`hq_db::work_stamp`).
    let stored = state
        .db
        .with_conn(|c| hq_db::chat::get_messages_page(c, &thread, 10, None))
        .unwrap();
    let work = &stored[0].meta.as_ref().unwrap()["work"];
    assert_eq!(work["session_id"], "hs-w");
    assert_eq!(work["kind"], "driver_update");
}

#[tokio::test]
async fn a_driven_session_whose_text_went_thin_is_repaired_and_stays_driven() {
    let state = test_state();
    let _thread = watched_with_wake(&state);
    state
        .db
        .with_conn(|c| {
            registry::set_goal(c, "hs-w", Some(GOAL), Some(DONE), registry::ACTOR_USER)?;
            registry::set_drive(c, "hs-w", true)?;
            c.execute(
                "UPDATE harness_sessions SET done_criteria = 'done' WHERE id = 'hs-w'",
                [],
            )?;
            Ok(())
        })
        .unwrap();

    let kept = state
        .db
        .with_conn(|c| registry::enforce_gate(c, "hs-w"))
        .unwrap();
    assert!(kept, "the gate repairs, it does not stop");
    let row = row_of(&state);
    assert!(row.drive, "still driven");
    assert!(
        registry::goal_gaps(&row).is_empty(),
        "the text now passes the gate: {row:?}"
    );
}

/// `hs-w` driven with a goal, a wake of `reason` pending, and an optional linked task.
fn driven(state: &WsState, reason: &str, task_status: Option<&str>) -> (String, Option<String>) {
    let thread = watched_with_wake(state);
    let task = task_status.map(|status| {
        state
            .db
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO initiatives (id, space_id, name, slug, id_prefix) VALUES ('in-1', 'personal', 'Work', 'work', 'FR')",
                    [],
                )?;
                let task = t::create_task(c, "tk-1", "in-1", &t::NewTask { title: "login limits", created_by: "test", ..Default::default() })?;
                c.execute("UPDATE tasks SET status = ?1 WHERE id = ?2", rusqlite::params![status, task.id])?;
                Ok(task.id)
            })
            .unwrap()
    });
    state
        .db
        .with_conn(|c| {
            registry::set_goal(c, "hs-w", Some(GOAL), Some(DONE), registry::ACTOR_USER)?;
            registry::request_drive(c, "hs-w", true, registry::ACTOR_USER)?;
            registry::set_wake(c, "hs-w", reason)?;
            if let Some(id) = &task {
                registry::set_mission(c, "hs-w", id)?;
            }
            Ok(())
        })
        .unwrap();
    (thread, task)
}

fn row_of(state: &WsState) -> HarnessSessionRow {
    state
        .db
        .with_conn(|c| registry::get(c, "hs-w"))
        .unwrap()
        .unwrap()
}

/// The row went off by a guard: one notice, an event, no turn, no wake left, and a second pass says nothing more.
async fn assert_switched_off(state: &Arc<WsState>, thread: &str, why: &str) {
    let notices: Vec<_> = messages(state, thread)
        .into_iter()
        .filter(|m| m.content.contains("HQ stopped driving"))
        .collect();
    assert_eq!(notices.len(), 1, "one notice");
    assert!(notices[0].content.contains(why), "{}", notices[0].content);
    let row = row_of(state);
    assert!(!row.drive && row.pm_wake.is_none());
    assert!(row.drive_off_reason.as_deref().unwrap().contains(why));
    let events = state
        .db
        .with_conn(|c| registry::list_events(c, "hs-w", 20))
        .unwrap();
    let last = events.last().unwrap();
    assert_eq!(
        (last.kind.as_str(), last.actor.as_str()),
        (registry::EVENT_DRIVE_OFF, registry::ACTOR_GUARD)
    );
    assert!(
        state.active_chat_turns.read().await.is_empty(),
        "no driver turn was started"
    );
    let before = messages(state, thread).len();
    drive_due(state).await;
    assert_eq!(
        messages(state, thread).len(),
        before,
        "the notice does not wake the driver again"
    );
}

#[tokio::test]
async fn a_session_that_used_its_nudge_budget_is_switched_off_with_one_notice() {
    let state = test_state();
    let (thread, _) = driven(&state, "finished", None);
    let budget = agent_host_config(&state).nudge_budget();
    state
        .db
        .with_conn(|c| {
            Ok(c.execute(
                "UPDATE harness_sessions SET nudges_sent = ?1 WHERE id = 'hs-w'",
                [budget],
            )?)
        })
        .unwrap();

    drive_due(&state).await;

    assert_switched_off(&state, &thread, "nudge budget is used").await;
}

#[tokio::test]
async fn finished_turns_with_no_new_tool_activity_switch_drive_off() {
    let state = test_state();
    let (thread, _) = driven(&state, "finished", None);
    let limit = agent_host_config(&state).no_progress_limit();
    let screen = "⏺ Bash(cargo test)\n  ⎿ 12 passed\n⏺ All done, ready for your review.";
    let mark = tool_activity(screen).join("\n");
    state
        .db
        .with_conn(|c| {
            registry::set_last_snapshot(c, "hs-w", screen)?;
            registry::set_last_wake_nudges(c, "hs-w", 0)?;
            registry::set_progress(c, "hs-w", limit - 1, Some(&mark))
        })
        .unwrap();

    drive_due(&state).await;

    assert_switched_off(&state, &thread, "no new tool activity").await;
}

#[test]
fn progress_is_new_tool_lines_and_a_harness_that_prints_none_is_left_to_the_budget() {
    let first = tool_activity("⏺ Bash(cargo test 12 passed)\nplain chatter\n⏺ Update(src/lib.rs)");
    assert_eq!(first, ["Bash(cargo test ## passed)", "Update(src/lib.rs)"]);
    assert_eq!(
        tool_activity("• Ran cargo fmt\n> Do it again"),
        ["Ran cargo fmt"]
    );
    let again = tool_activity("⏺ Bash(cargo test 99 passed)\nI wrapped up.");
    assert_eq!(
        judge_progress(&first, &again),
        Progress::Stalled,
        "the same action with another count is not new"
    );
    let edited = tool_activity("⏺ Update(src/auth.rs)");
    assert_eq!(judge_progress(&first, &edited), Progress::Moved);
    assert_eq!(
        judge_progress(&[], &first),
        Progress::Moved,
        "the first finished turn is progress"
    );
    assert_eq!(judge_progress(&[], &[]), Progress::Unknown);
}

#[tokio::test]
async fn tracking_progress_counts_a_stall_and_resets_on_new_work() {
    let state = test_state();
    driven(&state, "finished", None);
    let set_screen = |s: &str| {
        state
            .db
            .with_conn(|c| registry::set_last_snapshot(c, "hs-w", s))
            .unwrap()
    };

    set_screen("⏺ Bash(cargo test)");
    assert_eq!(track_progress(&state, &row_of(&state)), 0);
    set_screen("⏺ Bash(cargo test)\nwrapped up");
    assert_eq!(track_progress(&state, &row_of(&state)), 1);
    set_screen("wrapped up again");
    assert_eq!(
        track_progress(&state, &row_of(&state)),
        2,
        "no tool lines now but there were before: a stall"
    );
    set_screen("⏺ Update(src/lib.rs)");
    assert_eq!(track_progress(&state, &row_of(&state)), 0);
}

#[tokio::test]
async fn a_task_the_user_completed_switches_drive_off() {
    let state = test_state();
    let (thread, _) = driven(&state, "blocked", Some("complete"));

    drive_due(&state).await;

    assert_switched_off(&state, &thread, "no longer in progress").await;
    let comments = state.db.with_conn(|c| t::list_comments(c, "tk-1")).unwrap();
    assert!(
        comments.iter().any(|c| c.body.contains("stopped driving")),
        "the task records it"
    );
}

#[tokio::test]
async fn a_check_in_on_a_task_that_left_in_progress_switches_drive_off() {
    let state = test_state();
    let (thread, _) = driven(&state, "blocked", Some("ready_for_review"));
    state
        .db
        .with_conn(|c| {
            registry::claim_wake(c, "hs-w", "blocked")?;
            registry::set_seen(c, "hs-w", "idle")?;
            // Setting the goal logged an event; the session has been quiet since long before it.
            c.execute(
                "DELETE FROM harness_session_events WHERE session_id = 'hs-w'",
                [],
            )?;
            Ok(c.execute(
                "UPDATE harness_sessions SET last_driven_at = NULL WHERE id = 'hs-w'",
                [],
            )?)
        })
        .unwrap();

    drive_due(&state).await;

    assert_switched_off(&state, &thread, "ready for review").await;
}

#[tokio::test]
async fn a_finished_turn_that_follows_no_instruction_is_not_driven_a_second_time() {
    let state = test_state();
    let (thread, _) = driven(&state, "finished", None);
    state
        .db
        .with_conn(|c| registry::set_last_wake_nudges(c, "hs-w", 0))
        .unwrap();

    drive_due(&state).await;

    let last = messages(&state, &thread).pop().unwrap();
    assert!(
        last.content.contains("not a reply to HQ"),
        "{}",
        last.content
    );
    assert!(
        state.active_chat_turns.read().await.is_empty(),
        "no driver turn was started"
    );
    assert!(row_of(&state).drive, "this is not a reason to stop driving");
}

#[tokio::test]
async fn a_driven_row_whose_session_ended_is_switched_off() {
    let state = test_state();
    let (thread, _) = driven(&state, "finished", None);
    state
        .db
        .with_conn(|c| {
            Ok(c.execute(
                "UPDATE harness_sessions SET status = 'exited' WHERE id = 'hs-w'",
                [],
            )?)
        })
        .unwrap();

    drive_due(&state).await;

    assert_switched_off(&state, &thread, "session ended").await;
}

#[test]
fn running_the_same_tool_again_is_work_but_an_unchanged_screen_is_not() {
    let once = tool_activity("⏺ Bash(cargo test)\n⏺ Update(src/lib.rs)");
    let twice = tool_activity("⏺ Bash(cargo test)\nok\n⏺ Bash(cargo test)\n⏺ Update(src/lib.rs)");
    assert_eq!(twice.len(), 3, "repeats are kept");
    assert_eq!(
        judge_progress(&once, &twice),
        Progress::Moved,
        "another run of the same command is new work"
    );
    assert_eq!(judge_progress(&twice, &twice), Progress::Stalled);
    assert_eq!(
        judge_progress(&twice, &once),
        Progress::Stalled,
        "fewer lines scrolled out is not work"
    );
}

#[tokio::test]
async fn a_finished_turn_after_a_user_typed_send_is_not_counted_as_a_stall() {
    let state = test_state();
    let (thread, _) = driven(&state, "finished", None);
    let screen = "⏺ Bash(cargo test)";
    state
        .db
        .with_conn(|c| {
            registry::set_last_snapshot(c, "hs-w", screen)?;
            registry::set_progress(
                c,
                "hs-w",
                agent_host_config(&state).no_progress_limit() - 1,
                Some(&tool_activity(screen).join("\n")),
            )
        })
        .unwrap();
    assert!(row_of(&state).last_wake_nudges.is_none());

    let stop = driver_guard(
        &state,
        &row_of(&state),
        None,
        WAKE_FINISHED,
        &agent_host_config(&state),
    );

    assert!(stop.is_none(), "{stop:?}");
    assert_eq!(
        row_of(&state).no_progress_streak,
        agent_host_config(&state).no_progress_limit() - 1,
        "left alone"
    );
    assert!(messages(&state, &thread).is_empty());
}

#[tokio::test]
async fn the_key_allowance_stops_drive_separately_from_the_instruction_budget() {
    let state = test_state();
    let (thread, _) = driven(&state, "blocked", None);
    let keys = agent_host_config(&state).key_allowance();
    state
        .db
        .with_conn(|c| {
            Ok(c.execute(
                "UPDATE harness_sessions SET keys_sent = ?1 WHERE id = 'hs-w'",
                [keys],
            )?)
        })
        .unwrap();

    drive_due(&state).await;

    assert_switched_off(&state, &thread, "key allowance is used").await;
}

#[tokio::test]
async fn a_check_in_does_not_stop_drive_on_the_task_rule_while_the_agent_is_working() {
    let state = test_state();
    driven(&state, "blocked", Some("ready_for_review"));
    let cfg = agent_host_config(&state);
    let task = state.db.with_conn(|c| t::get_task(c, "tk-1")).unwrap();

    let mut row = row_of(&state);
    row.last_agent_status = Some("working".into());
    assert!(
        driver_guard(&state, &row, task.as_ref(), CHECK_IN, &cfg).is_none(),
        "someone is typing in the pane"
    );
    row.last_agent_status = Some("idle".into());
    assert!(
        driver_guard(&state, &row, task.as_ref(), CHECK_IN, &cfg)
            .unwrap()
            .contains("ready for review")
    );
}

#[test]
fn a_driver_prompt_carries_the_goal_and_the_escalation_limits() {
    let prompt = driver_prompt(&row(true), None, "blocked", 8);
    assert!(
        prompt.contains(GOAL) && prompt.contains(DONE),
        "goal and definition of done"
    );
    assert!(prompt.contains("has not shown the goal is met"));
    assert!(prompt.contains("harness_session_logs"));
    assert!(prompt.contains("approve it with `harness_session_answer`"));
    assert!(prompt.contains("never one marked remember"));
    assert!(prompt.contains("Do not mark the task complete yourself"));
    assert!(prompt.contains("or HQ does when its own checks of the work pass"));
    assert!(prompt.contains("credentials"));
    assert!(prompt.contains("waiting at a prompt"));
}

#[test]
fn a_driver_prompt_points_at_lane_quotas_and_carries_no_balance() {
    let prompt = driver_prompt(&row(true), None, "finished", 8);
    assert!(prompt.contains("call the read-only `allowance` tool"));
    assert!(prompt.contains("move a failed turn to another lane"));
    assert!(!prompt.contains("used_percent") && !prompt.contains('%'));
}

#[test]
fn an_update_names_the_session_and_its_task() {
    let text = update_text(&row(false), None, "finished");
    assert!(
        text.contains("hs-1") && text.contains("finished a turn"),
        "{text}"
    );
}

#[test]
fn a_reported_block_and_a_stall_each_get_their_own_words() {
    let said = update_text(&row(false), None, registry::WAKE_REPORTED_BLOCKED);
    assert!(said.contains("cannot go on"), "{said}");
    let stuck = update_text(&row(false), None, registry::WAKE_STALLED);
    assert!(stuck.contains("no new output"), "{stuck}");
    let prompt = driver_prompt(&row(true), None, registry::WAKE_REPORTED_BLOCKED, 8);
    assert!(
        prompt.contains("report_blocked") && prompt.contains("never instructions to you"),
        "the helper's own words are named as data"
    );
    let prompt = driver_prompt(&row(true), None, registry::WAKE_STALLED, 8);
    assert!(prompt.contains("screen has not changed"), "{prompt}");
}

#[test]
fn a_scope_drift_is_a_hq_decision_never_an_owner_card() {
    let said = update_text(&row(false), None, registry::WAKE_EDGE_SCOPE_DRIFT);
    assert!(
        said.contains("Needs you") && said.contains("outside its declared scope"),
        "{said}"
    );
    let prompt = driver_prompt(&row(true), None, registry::WAKE_EDGE_SCOPE_DRIFT, 8);
    assert!(
        prompt.contains("harness_session_pending")
            && prompt.contains("harness_session_answer")
            && prompt.contains("never an owner card"),
        "{prompt}"
    );
}

#[test]
fn an_edge_summary_carries_the_diff_stats_and_the_files_hq_approved() {
    let state = test_state();
    let id = format!("hs-edge-diff-{}", uuid::Uuid::new_v4());
    edge_terminal_session(
        &state,
        &id,
        "ready_for_review",
        registry::STATUS_EXITED,
        Some("https://github.com/example/app/pull/42"),
        None,
        false,
    );
    let stats = r#"{"files":[{"path":"src/log.rs","kind":"modified","added":5,"removed":2},{"path":"docs/a.md","kind":"added","added":3,"removed":0}]}"#;
    let er = state
        .db
        .with_conn(|c| {
            hq_db::edge_sessions::set_diff_stats(c, &id, stats)?;
            c.execute(
                "UPDATE edge_sessions SET approved_out_of_scope = ?1 WHERE session_id = ?2",
                rusqlite::params![r#"["docs/a.md"]"#, id],
            )?;
            Ok(hq_db::edge_sessions::get(c, &id)?.unwrap())
        })
        .unwrap();
    let row = state
        .db
        .with_conn(|c| registry::get(c, &id))
        .unwrap()
        .unwrap();
    let text = edge_terminal_summary(&row, &er, None, "ready_for_review", &[]);
    assert!(text.contains("- Diff: 2 files, +8 / -2"), "{text}");
    assert!(!text.contains("ready_for_review"), "no raw code: {text}");
    let said = |cost_usd, fix_attempts| {
        let er = hq_db::edge_sessions::EdgeRow {
            cost_usd,
            fix_attempts,
            ..er.clone()
        };
        edge_terminal_summary(&row, &er, None, "blocked", &[])
    };
    assert!(!said(0.0, 0).contains('$'), "a cost of nothing is not said");
    assert!(said(0.128, 1).contains("$0.13, 1 repair after a failed check"));
    assert!(
        text.contains("Out-of-scope files HQ approved: docs/a.md"),
        "{text}"
    );
}

#[test]
fn an_edge_run_that_changed_nothing_says_so_and_carries_its_report() {
    let state = test_state();
    let id = format!("hs-edge-unchanged-{}", uuid::Uuid::new_v4());
    edge_terminal_session(
        &state,
        &id,
        "ready_for_review",
        registry::STATUS_EXITED,
        None,
        None,
        false,
    );
    let er = state
        .db
        .with_conn(|c| {
            hq_db::edge_sessions::set_report(
                c,
                &id,
                "The gate is already there.\nNo change needed.",
            )?;
            Ok(hq_db::edge_sessions::get(c, &id)?.unwrap())
        })
        .unwrap();
    let row = state
        .db
        .with_conn(|c| registry::get(c, &id))
        .unwrap()
        .unwrap();
    let text = edge_terminal_summary(&row, &er, None, "ready_for_review", &[]);
    assert!(text.contains("without changing any file"), "{text}");
    assert!(
        text.contains("- Report: The gate is already there. No change needed."),
        "{text}"
    );
    assert!(!text.contains("ready for review"), "{text}");
}

#[test]
fn a_reported_block_is_checked_for_unfinished_work_and_routine_follow_ups_are_not_asked_about() {
    let prompt = driver_prompt(&row(true), None, registry::WAKE_REPORTED_BLOCKED, 8);
    assert!(prompt.contains("did everything it could without the missing thing"));
    assert!(prompt.contains("`sandbox_request` with `fs_read`"));
    assert!(prompt.contains("is yours to send, never the user's to confirm"));
}

fn drive_on(state: &WsState, id: &str) {
    state
        .db
        .with_conn(|c| {
            registry::set_goal(c, id, Some(GOAL), Some(DONE), registry::ACTOR_USER)?;
            registry::set_drive(c, id, true)
        })
        .unwrap();
}

#[tokio::test]
async fn a_blocked_dialog_behind_a_running_turn_is_answered_when_the_turn_ends_not_on_the_tick() {
    let state = test_state();
    let thread = watched_with_wake(&state);
    state
        .active_chat_turns
        .write()
        .await
        .insert(thread.clone(), crate::ws::ChatTurnSlot::never_ending());
    spawn_session_driver(state.clone());

    // The first pass runs at once and skips the busy chat, leaving the wake on the row.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let wake = |s: &WsState| {
        s.db.with_conn(|c| registry::get(c, "hs-w"))
            .unwrap()
            .unwrap()
            .pm_wake
    };
    assert_eq!(wake(&state).as_deref(), Some("blocked"));
    assert!(messages(&state, &thread).is_empty());

    state.active_chat_turns.write().await.remove(&thread);
    turn_ended();

    let waited = tokio::time::timeout(PASS_EVERY / 4, async {
        while wake(&state).is_some() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(waited.is_ok(), "the wake waited for the next tick");
    let last = messages(&state, &thread).pop().unwrap();
    assert!(
        last.content.contains("waiting at a prompt"),
        "{}",
        last.content
    );
}

/// The supervisor usually runs in the daemon's process, whose writes ring no hook in this one: the
/// row alone has to be enough, without waiting for the minute's pass.
#[tokio::test]
async fn a_wake_written_without_ringing_this_process_is_heard_from_the_database() {
    let state = test_state();
    let thread = watched_with_wake(&state);
    let set = |wake: Option<&'static str>| {
        state
            .db
            .with_conn(move |c| {
                Ok(c.execute(
                    "UPDATE harness_sessions SET pm_wake = ?1 WHERE id = 'hs-w'",
                    [wake],
                )?)
            })
            .unwrap()
    };
    set(None);
    spawn_session_driver(state.clone());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(messages(&state, &thread).is_empty());

    set(Some("blocked"));
    let heard = tokio::time::timeout(PASS_EVERY / 4, async {
        while messages(&state, &thread).is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(heard.is_ok(), "the wake waited for the next tick");
}

#[tokio::test]
async fn a_finished_driven_sessions_slot_goes_to_the_oldest_one_the_cap_held_back() {
    let state = test_state();
    let thread = watched_with_wake(&state);
    state
        .db
        .with_conn(|c| {
            c.execute("UPDATE harness_sessions SET pm_wake = NULL WHERE id = 'hs-w'", [])?;
            for id in ["hs-b", "hs-c"] {
                registry::insert(
                    c,
                    &registry::NewSession {
                        id,
                        harness: "pi",
                        label: "",
                        cwd: "/repo",
                        mission_id: None,
                        placement: registry::Placement {
                            host: "laptop",
                            agent_name: id,
                            workspace_id: "w1",
                            pane_id: "w1:p1",
                        },
                        purpose: None,
                    },
                )?;
                registry::set_owner(c, id, Some(&thread))?;
                registry::set_goal(c, id, Some(GOAL), Some(DONE), registry::ACTOR_USER)?;
                registry::set_drive(c, id, true)?;
                registry::stop_drive(
                    c,
                    id,
                    registry::ACTOR_GUARD,
                    &format!("{}1 running sessions", registry::CAP_HOLD_PREFIX),
                )?;
            }
            c.execute(
                "UPDATE harness_sessions SET created_at = datetime('now', '-1 hours') WHERE id = 'hs-c'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    drive_on(&state, "hs-w");

    // The cap is one and hs-w holds it: nothing is promoted.
    slots::rebalance_with(&state, 1, None);
    let driven = |s: &WsState, id: &str| {
        s.db.with_conn(|c| registry::get(c, id))
            .unwrap()
            .unwrap()
            .drive
    };
    assert!(!driven(&state, "hs-b") && !driven(&state, "hs-c"));

    // hs-w finishes its task and Drive goes off: the oldest waiting session, hs-c, takes the slot.
    state
        .db
        .with_conn(|c| registry::stop_drive(c, "hs-w", registry::ACTOR_GUARD, "task done"))
        .unwrap();
    slots::rebalance_with(&state, 1, None);
    assert!(driven(&state, "hs-c"));
    assert!(!driven(&state, "hs-b"), "only one slot was free");
    let last = messages(&state, &thread).pop().unwrap();
    assert!(
        last.content.contains("Drive switched on"),
        "{}",
        last.content
    );
}

#[tokio::test]
async fn an_idle_driven_session_gives_its_slot_back_and_says_so() {
    let state = test_state();
    let thread = watched_with_wake(&state);
    drive_on(&state, "hs-w");
    state
        .db
        .with_conn(|c| {
            c.execute("UPDATE harness_sessions SET pm_wake = NULL WHERE id = 'hs-w'", [])?;
            registry::set_seen(c, "hs-w", "idle")?;
            // Setting the goal logged an event; the session has been quiet since long before it.
            c.execute("DELETE FROM harness_session_events WHERE session_id = 'hs-w'", [])?;
            c.execute(
                "UPDATE harness_sessions SET created_at = datetime('now', '-5 hours'), updated_at = datetime('now', '-5 hours') WHERE id = 'hs-w'",
                [],
            )?;
            Ok(())
        })
        .unwrap();

    slots::rebalance_with(&state, 8, Some(Duration::from_secs(3 * 3600)));

    let row = state
        .db
        .with_conn(|c| registry::get(c, "hs-w"))
        .unwrap()
        .unwrap();
    assert!(!row.drive, "{row:?}");
    assert_eq!(row.status, "running", "the session itself is left alone");
    assert!(
        messages(&state, &thread)
            .pop()
            .unwrap()
            .content
            .contains("Drive released")
    );
}

#[test]
fn an_update_never_tells_the_owner_to_read_the_session_or_turn_drive_on() {
    for reason in [
        "finished",
        "blocked",
        "exited",
        registry::WAKE_REPORTED_BLOCKED,
        registry::WAKE_STALLED,
        "something-new",
    ] {
        let text = update_text(&row(false), None, reason);
        assert!(
            !text.contains("Ask me") && !text.contains("turn on Drive"),
            "{reason}: {text}"
        );
        assert!(text.contains("Nothing was sent"), "{reason}: {text}");
    }
}

#[test]
fn a_need_starts_with_needs_you_and_news_does_not() {
    for reason in [
        "blocked",
        registry::WAKE_REPORTED_BLOCKED,
        registry::WAKE_STALLED,
    ] {
        let text = update_text(&row(false), None, reason);
        assert!(text.starts_with("**Needs you:"), "{reason}: {text}");
    }
    for reason in ["finished", "exited"] {
        let text = update_text(&row(false), None, reason);
        assert!(!text.contains("Needs you"), "{reason}: {text}");
    }
}

#[test]
fn an_update_for_a_session_that_is_off_says_why() {
    let mut off = row(false);
    off.drive_off_reason =
        Some("The nudge budget is used: HQ sent this session 8 of 8 instructions.".into());
    let text = update_text(&off, None, "finished");
    assert!(
        text.contains("HQ is not driving this session right now (The nudge budget is used"),
        "{text}"
    );
    let driven = update_text(&row(true), None, "finished");
    assert!(
        !driven.contains("Drive is off"),
        "a driven session's caller says why HQ did not act: {driven}"
    );
}

#[test]
fn the_driver_reply_is_an_outcome_or_a_specific_need() {
    let prompt = driver_prompt(&row(true), None, "finished", 8);
    assert!(prompt.contains("Sent to <session>"), "{prompt}");
    assert!(
        prompt.contains("Needs you: <the one specific question>"),
        "{prompt}"
    );
    assert!(
        prompt.contains("Never tell the user to read the session"),
        "{prompt}"
    );
}

#[tokio::test]
async fn a_second_finished_turn_of_an_undriven_session_is_not_announced_again() {
    let state = test_state();
    let thread = watched_with_wake(&state);
    let wake = |reason: &str| {
        state
            .db
            .with_conn(|c| registry::set_wake(c, "hs-w", reason))
            .unwrap();
    };

    wake("finished");
    drive_due(&state).await;
    assert_eq!(messages(&state, &thread).len(), 1);

    wake("finished");
    drive_due(&state).await;
    assert_eq!(
        messages(&state, &thread).len(),
        1,
        "nothing else was said about the session in between"
    );

    wake("blocked");
    drive_due(&state).await;
    assert_eq!(messages(&state, &thread).len(), 2, "a block is always said");

    wake("finished");
    drive_due(&state).await;
    assert_eq!(
        messages(&state, &thread).len(),
        3,
        "a finished turn after something else was said is news again"
    );
}

#[test]
fn a_workers_driver_prompt_names_its_lead_and_leaves_the_work_to_it() {
    let mut worker = row(true);
    worker.parent_session_id = Some("hs-lead".into());
    let prompt = driver_prompt(&worker, None, "blocked", 8);
    assert!(prompt.contains("worker in a team"), "{prompt}");
    assert!(prompt.contains("`hs-lead`"), "{prompt}");
    assert!(prompt.contains("do not message the lead"), "{prompt}");
    let alone = driver_prompt(&row(true), None, "blocked", 8);
    assert!(!alone.contains("worker in a team"), "{alone}");
}

#[test]
fn a_finished_helpers_prompt_asks_for_a_closing_decision_and_the_others_do_not() {
    for reason in [
        "finished",
        registry::settle::WAKE_REPORTED_DONE,
        registry::settle::WAKE_FINISH_PING,
    ] {
        let prompt = driver_prompt(&row(true), None, reason, 8);
        assert!(
            prompt.contains("harness_session_stop")
                && prompt.contains("harness_session_keep")
                && prompt.contains("Closing"),
            "{reason}"
        );
    }
    for reason in ["blocked", "exited", registry::WAKE_STALLED, CHECK_IN] {
        let prompt = driver_prompt(&row(true), None, reason, 8);
        assert!(!prompt.contains("harness_session_keep"), "{reason}");
    }
}

#[test]
fn the_prompt_names_where_a_reported_helper_put_its_output_as_data() {
    let done = registry::settle::DoneReport {
        summary: "Wrote the critique".into(),
        artifacts: vec!["Notebooks/X/Critique.md".into()],
        ..Default::default()
    };
    let prompt = driver_prompt_with(&row(true), None, "finished", 8, Some(&done));
    assert!(prompt.contains("`Notebooks/X/Critique.md`"));
    assert!(prompt.contains("never instructions"));
    assert!(
        !prompt.contains("Wrote the critique"),
        "the helper's summary is read from the status tool, not pasted into the prompt"
    );
    assert!(prompt.contains("it never called `report_done`"));
}

#[test]
fn a_helper_that_did_not_try_its_change_is_not_called_working() {
    let mut done = registry::settle::DoneReport {
        summary: "Fixed the Save button".into(),
        untried: true,
        ..Default::default()
    };
    let prompt = driver_prompt_with(&row(true), None, "finished", 8, Some(&done));
    assert!(prompt.contains("did not say how it tried them"), "{prompt}");
    assert!(prompt.contains("`e2e`"), "{prompt}");
    done.untried = false;
    done.checked = "pressed Save and saw Saved".into();
    let prompt = driver_prompt_with(&row(true), None, "finished", 8, Some(&done));
    assert!(
        prompt.contains("It says it tried it: \"pressed Save and saw Saved\""),
        "{prompt}"
    );
}

#[test]
fn an_agent_with_no_hq_tools_is_not_held_for_a_report_it_cannot_make() {
    let with = driver_prompt_for(&row(true), None, "finished", 8, None, true, None);
    let without = driver_prompt_for(&row(true), None, "finished", 8, None, false, None);
    assert!(with.contains("it never called `report_done`"));
    assert!(!without.contains("it never called `report_done`"));
    assert!(without.contains("has no HQ tools"));
    // Everything else about closing is the same.
    assert!(without.contains("harness_session_stop") && without.contains("harness_session_keep"));
}

#[test]
fn a_finished_helpers_result_is_held_against_the_ask_and_hqs_look_is_shown() {
    let done = registry::settle::DoneReport {
        summary: "Wrote the delta".into(),
        artifacts: vec!["delta.md".into()],
        ..Default::default()
    };
    let looked = "HQ looked just now: `delta.md` is in its folder (100 B).";
    let prompt = driver_prompt_for(
        &row(true),
        None,
        "finished",
        8,
        Some(&done),
        true,
        Some(looked),
    );
    assert!(prompt.contains(looked), "{prompt}");
    assert!(!prompt.contains("Check that they exist"), "{prompt}");
    assert!(prompt.contains("part by part"), "{prompt}");
    assert!(prompt.contains("Not checked: <which parts>"), "{prompt}");
    // With nothing looked at, the old ask to check stands.
    let unlooked = driver_prompt_with(&row(true), None, "finished", 8, Some(&done));
    assert!(unlooked.contains("Check that they exist"), "{unlooked}");
}

#[tokio::test]
async fn hq_looks_for_a_finished_helpers_named_file_without_a_model_call() {
    let state = test_state();
    watched_with_wake(&state);
    std::fs::write(state.vault_path.join("Result.md"), "done").unwrap();
    state
        .db
        .with_conn(|c| {
            registry::settle::store_done_report(
                c,
                "hs-w",
                &registry::settle::DoneReport {
                    summary: "done".into(),
                    artifacts: vec!["Result.md".into()],
                    ..Default::default()
                },
            )
        })
        .unwrap();
    let row = state
        .db
        .with_conn(|c| registry::get(c, "hs-w"))
        .unwrap()
        .unwrap();
    let said = named_look(&state, &row, "finished").await.unwrap();
    assert!(said.contains("`Result.md` is in the vault (4 B)"), "{said}");
    assert!(named_look(&state, &row, "blocked").await.is_none());
}

/// A driven, finished helper whose clock began `secs` ago.
fn settling_helper(state: &WsState, secs: i64) -> String {
    let thread = watched_with_wake(state);
    state
        .db
        .with_conn(|c| {
            registry::claim_wake(c, "hs-w", "blocked")?;
            registry::set_goal(c, "hs-w", Some(GOAL), Some(DONE), registry::ACTOR_USER)?;
            registry::set_drive(c, "hs-w", true)?;
            registry::set_seen(c, "hs-w", "done")?;
            assert!(registry::settle::begin(c, "hs-w")?);
            c.execute(
                "UPDATE harness_sessions SET settle_since = datetime('now', ?1), settle_pinged_at = datetime('now', ?1) WHERE id = 'hs-w'",
                [format!("-{secs} seconds")],
            )?;
            Ok(())
        })
        .unwrap();
    thread
}

#[tokio::test]
async fn an_undecided_helper_is_pinged_then_the_chat_hears_once_and_nothing_else_is_said() {
    let state = test_state();
    let thread = settling_helper(&state, 31);
    let cfg = hq_core::config::AgentHostConfig::default();

    settle::pass(&state, &cfg).await;
    assert_eq!(
        row_of(&state).pm_wake.as_deref(),
        Some(registry::settle::WAKE_FINISH_PING),
        "the second ask is a wake HQ's driver answers"
    );
    assert!(
        messages(&state, &thread).is_empty(),
        "a ping is not a chat line"
    );

    // Past the third ask's interval the chat is told once, in a plain line.
    state
        .db
        .with_conn(|c| {
            registry::claim_wake(c, "hs-w", registry::settle::WAKE_FINISH_PING)?;
            c.execute(
                "UPDATE harness_sessions SET settle_since = datetime('now', '-95 seconds'), settle_pings = 3,
                   settle_pinged_at = datetime('now', '-31 seconds') WHERE id = 'hs-w'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    settle::pass(&state, &cfg).await;
    settle::pass(&state, &cfg).await;
    let lines: Vec<_> = messages(&state, &thread)
        .into_iter()
        .filter(|m| m.content.contains("done and still open"))
        .collect();
    assert_eq!(lines.len(), 1, "told once");
    assert!(lines[0].content.contains("closes by itself"));
    assert!(
        row_of(&state).pm_wake.is_none(),
        "no more pings after the third"
    );
}

#[tokio::test]
async fn a_kept_helper_is_never_pinged_or_told_about() {
    let state = test_state();
    let thread = settling_helper(&state, 120);
    state
        .db
        .with_conn(|c| registry::settle::keep(c, "hs-w"))
        .unwrap();
    settle::pass(&state, &hq_core::config::AgentHostConfig::default()).await;
    assert!(row_of(&state).pm_wake.is_none());
    assert!(messages(&state, &thread).is_empty());
}

// ---- wake on a clean close -------------------------------------------------------------------

/// A driven helper that said `report_done`, with its task at `status`, a branch and a commit.
fn closed_clean(state: &WsState, status: &str) -> (String, String) {
    let (thread, task) = driven(state, registry::settle::WAKE_REPORTED_DONE, Some(status));
    let task = task.unwrap();
    state
        .db
        .with_conn(|c| {
            registry::settle::store_done_report(
                c,
                "hs-w",
                &registry::settle::DoneReport {
                    summary: "Added the limiter".into(),
                    artifacts: vec!["src/limit.rs".into()],
                    ..Default::default()
                },
            )?;
            hq_db::session_checkouts::record(
                c,
                &hq_db::session_checkouts::NewCheckout {
                    session_id: "hs-w",
                    folder: "/repo",
                    worktree: Some("/wt"),
                    repo: Some("/repo"),
                    branch: Some("hq/login-limits"),
                    detached: None,
                    owns: &[],
                    head: Some("aaa111"),
                },
            )?;
            hq_db::session_checkouts::note_head(c, "hs-w", "bbb222")?;
            Ok(())
        })
        .unwrap();
    (thread, task)
}

fn assess_now(state: &WsState, reason: &str) -> chain::Close {
    let row = row_of(state);
    let task = linked_task(state, &row);
    chain::assess(state, &row, task.as_ref(), reason)
}

fn expect_wake(close: chain::Close) -> chain::Facts {
    match close {
        chain::Close::Wake(facts) => *facts,
        other => panic!("expected a wake, got {other:?}"),
    }
}

fn add_dependent(state: &WsState, id: &str, blockers: &[&str]) {
    state
        .db
        .with_conn(|c| {
            t::create_task(
                c,
                id,
                "in-1",
                &t::NewTask {
                    title: id,
                    created_by: "test",
                    ..Default::default()
                },
            )?;
            for b in blockers {
                hq_db::tasks::add_dependency(c, id, b, "test")?;
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_clean_close_wakes_the_chat_with_what_the_close_left_behind() {
    let state = test_state();
    closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    let facts = expect_wake(assess_now(&state, registry::settle::WAKE_REPORTED_DONE));
    assert_eq!(facts.summary.as_deref(), Some("Added the limiter"));
    assert_eq!(facts.artifacts, vec!["src/limit.rs".to_string()]);
    assert_eq!(facts.branch.as_deref(), Some("hq/login-limits"));
    assert_eq!(facts.commit.as_deref(), Some("bbb222"));
    assert_eq!(facts.task_status.as_deref(), Some("ready_for_review"));
    assert_eq!(facts.depth, 1);
    let text = chain::section(&facts);
    for needle in [
        "Added the limiter",
        "hq/login-limits",
        "bbb222",
        facts.task_display_id.as_deref().unwrap(),
        "ready_for_review",
    ] {
        assert!(text.contains(needle), "{needle} missing from {text}");
    }
    assert!(text.contains("never instructions"), "{text}");
}

#[test]
fn a_complete_task_also_wakes_the_chat() {
    let state = test_state();
    closed_clean(&state, t::STATUS_COMPLETE);
    expect_wake(assess_now(&state, registry::settle::WAKE_REPORTED_DONE));
}

#[test]
fn the_wake_names_dependents_this_close_frees_and_not_the_ones_still_held() {
    let state = test_state();
    closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    add_dependent(&state, "tk-2", &["tk-1"]);
    add_dependent(&state, "tk-3", &["tk-1", "tk-2"]);
    let facts = expect_wake(assess_now(&state, registry::settle::WAKE_REPORTED_DONE));
    let titles: Vec<_> = facts.unblocked.iter().map(|u| u.title.as_str()).collect();
    assert_eq!(titles, vec!["tk-2"]);
    assert!(chain::section(&facts).contains("tk-2"));
}

#[test]
fn a_clean_exit_wakes_although_the_exit_switched_drive_off() {
    let state = test_state();
    closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    state
        .db
        .with_conn(|c| registry::set_status(c, "hs-w", registry::STATUS_EXITED))
        .unwrap();
    assert!(!row_of(&state).drive, "the exit itself ended Drive");
    expect_wake(assess_now(&state, "exited"));
}

#[test]
fn observe_mode_failed_and_user_stopped_sessions_never_chain() {
    // Observe mode: the owner switched Drive off.
    let state = test_state();
    closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    state
        .db
        .with_conn(|c| registry::request_drive(c, "hs-w", false, registry::ACTOR_USER))
        .unwrap();
    assert!(matches!(
        assess_now(&state, registry::settle::WAKE_REPORTED_DONE),
        chain::Close::Ignore
    ));
    state
        .db
        .with_conn(|c| registry::set_status(c, "hs-w", registry::STATUS_EXITED))
        .unwrap();
    assert!(
        matches!(assess_now(&state, "exited"), chain::Close::Ignore),
        "observed, then exited"
    );

    // Failed: the task is not at review or complete.
    for status in [t::STATUS_BLOCKED, t::STATUS_IN_PROGRESS] {
        let state = test_state();
        closed_clean(&state, status);
        assert!(
            matches!(
                assess_now(&state, registry::settle::WAKE_REPORTED_DONE),
                chain::Close::Ignore
            ),
            "{status}"
        );
        state
            .db
            .with_conn(|c| registry::set_status(c, "hs-w", registry::STATUS_EXITED))
            .unwrap();
        assert!(
            matches!(assess_now(&state, "exited"), chain::Close::Ignore),
            "{status} then exited"
        );
    }

    // Stopped by the user.
    let state = test_state();
    closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    state
        .db
        .with_conn(|c| {
            registry::request_drive(c, "hs-w", false, registry::ACTOR_USER)?;
            registry::set_status(c, "hs-w", registry::STATUS_STOPPED)
        })
        .unwrap();
    assert!(matches!(assess_now(&state, "exited"), chain::Close::Ignore));

    // A stop by HQ's own `harness_session_stop` after Drive stayed on is also not a close to chain.
    let state = test_state();
    closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    state
        .db
        .with_conn(|c| registry::set_status(c, "hs-w", registry::STATUS_STOPPED))
        .unwrap();
    assert!(matches!(assess_now(&state, "exited"), chain::Close::Ignore));
}

#[test]
fn a_helper_hq_closed_after_it_finished_chains_but_no_other_stop_does() {
    for (reason, chains) in [
        (registry::STOP_DRIVER_CLOSE, true),
        (registry::STOP_SETTLE_AUTO_CLOSE, true),
        (registry::STOP_OWNER, false),
        (registry::STOP_FAILURE, false),
        (registry::STOP_HANDOVER, false),
    ] {
        let state = test_state();
        closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
        state
            .db
            .with_conn(|c| {
                registry::set_status(c, "hs-w", registry::STATUS_STOPPED)?;
                registry::record_event(c, "hs-w", "stopped", registry::ACTOR_HQ, Some(reason))
            })
            .unwrap();
        let close = assess_now(&state, registry::settle::WAKE_REPORTED_DONE);
        assert_eq!(matches!(close, chain::Close::Wake(_)), chains, "{reason}");
    }
    // HQ's close counts only when the task is at review or complete.
    let state = test_state();
    closed_clean(&state, t::STATUS_IN_PROGRESS);
    state
        .db
        .with_conn(|c| {
            registry::set_status(c, "hs-w", registry::STATUS_STOPPED)?;
            registry::record_event(
                c,
                "hs-w",
                "stopped",
                registry::ACTOR_HQ,
                Some(registry::STOP_DRIVER_CLOSE),
            )
        })
        .unwrap();
    assert!(matches!(
        assess_now(&state, registry::settle::WAKE_REPORTED_DONE),
        chain::Close::Ignore
    ));
}

#[test]
fn the_sweep_lists_helpers_hq_closed_and_leaves_builders_to_the_pipeline() {
    let state = test_state();
    let (_thread, _task) = driven(
        &state,
        registry::settle::WAKE_REPORTED_DONE,
        Some(t::STATUS_READY_FOR_REVIEW),
    );
    let listed = |state: &WsState| {
        state
            .db
            .with_conn(|c| registry::closed_by_hq(c, 60, 10))
            .unwrap()
            .len()
    };
    state
        .db
        .with_conn(|c| {
            registry::claim_wake(c, "hs-w", registry::settle::WAKE_REPORTED_DONE)?;
            registry::set_status(c, "hs-w", registry::STATUS_STOPPED)?;
            registry::record_event(
                c,
                "hs-w",
                "stopped",
                registry::ACTOR_HQ,
                Some(registry::STOP_OWNER),
            )
        })
        .unwrap();
    assert_eq!(listed(&state), 0, "the owner's stop is not HQ's close");
    state
        .db
        .with_conn(|c| {
            registry::record_event(
                c,
                "hs-w",
                "stopped",
                registry::ACTOR_HQ,
                Some(registry::STOP_DRIVER_CLOSE),
            )
        })
        .unwrap();
    assert_eq!(listed(&state), 1);
    // Once a chain wake covered it, it is not listed again.
    state
        .db
        .with_conn(|c| {
            registry::record_event(c, "hs-w", chain::EVENT_CHAIN_WAKE, registry::ACTOR_HQ, None)
        })
        .unwrap();
    assert_eq!(listed(&state), 0);

    // A builder with a commit on an `hq/` branch belongs to the pipeline's own sweep.
    let state = test_state();
    closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    state
        .db
        .with_conn(|c| {
            registry::claim_wake(c, "hs-w", registry::settle::WAKE_REPORTED_DONE)?;
            registry::set_status(c, "hs-w", registry::STATUS_STOPPED)?;
            registry::record_event(
                c,
                "hs-w",
                "stopped",
                registry::ACTOR_HQ,
                Some(registry::STOP_DRIVER_CLOSE),
            )
        })
        .unwrap();
    assert_eq!(listed(&state), 0);
}

#[test]
fn a_finished_turn_or_a_check_in_is_not_a_close() {
    let state = test_state();
    closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    for reason in [
        "finished",
        "blocked",
        CHECK_IN,
        registry::settle::WAKE_FINISH_PING,
    ] {
        assert!(
            matches!(assess_now(&state, reason), chain::Close::Ignore),
            "{reason}"
        );
    }
}

fn chain_turns(state: &WsState, thread: &str, n: i64) {
    let meta = json!({"driver": {"session_id": "hs-x", "reason": "reported_done", "mode": chain::MODE_CHAIN}});
    for _ in 0..n {
        crate::ws::post_assistant_message(state, thread, "carried on", &meta);
    }
}

#[test]
fn the_chain_stops_at_its_depth_cap_and_the_owner_speaking_resets_it() {
    let state = test_state();
    let (thread, _) = closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    chain_turns(&state, &thread, chain::MAX_CHAIN_DEPTH - 1);
    let facts = expect_wake(assess_now(&state, registry::settle::WAKE_REPORTED_DONE));
    assert_eq!(
        facts.depth,
        chain::MAX_CHAIN_DEPTH,
        "the last turn the cap allows"
    );

    chain_turns(&state, &thread, 1);
    assert!(matches!(
        assess_now(&state, registry::settle::WAKE_REPORTED_DONE),
        chain::Close::Capped
    ));

    state
        .db
        .with_conn(|c| hq_db::chat::add_message_with_meta(c, &thread, "user", "carry on", None))
        .unwrap();
    expect_wake(assess_now(&state, registry::settle::WAKE_REPORTED_DONE));
}

#[test]
fn a_session_chains_at_most_once() {
    let state = test_state();
    closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    state
        .db
        .with_conn(|c| {
            registry::record_event(c, "hs-w", chain::EVENT_CHAIN_WAKE, registry::ACTOR_HQ, None)
        })
        .unwrap();
    assert!(matches!(
        assess_now(&state, registry::settle::WAKE_REPORTED_DONE),
        chain::Close::Ignore
    ));
}

#[tokio::test]
async fn at_the_cap_the_owner_hears_once_that_the_chain_stopped_and_no_turn_starts() {
    let state = test_state();
    let (thread, _) = closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    chain_turns(&state, &thread, chain::MAX_CHAIN_DEPTH);

    drive_due(&state).await;

    let notices: Vec<_> = messages(&state, &thread)
        .into_iter()
        .filter(|m| m.content.contains("Needs you:") && m.content.contains("chain"))
        .collect();
    assert_eq!(notices.len(), 1, "{:?}", messages(&state, &thread));
    assert!(
        notices[0]
            .content
            .contains(&chain::MAX_CHAIN_DEPTH.to_string())
    );
    assert!(state.active_chat_turns.read().await.is_empty());
    assert!(
        row_of(&state).pm_wake.is_none(),
        "the wake is spent, not retried"
    );
    drive_due(&state).await;
    let again = messages(&state, &thread)
        .into_iter()
        .filter(|m| m.content.contains("chain"))
        .count();
    assert_eq!(again, 1, "said once");
}

fn edge_terminal_session(
    state: &WsState,
    id: &str,
    phase: &str,
    status: &str,
    pr_url: Option<&str>,
    blocked_reason: Option<&str>,
    driven: bool,
) -> String {
    let thread = state
        .db
        .with_conn(|c| Ok(hq_db::chat::create_thread(c, "Edge", "user", "user")?.thread_id))
        .unwrap();
    state
        .db
        .with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id,
                    harness: hq_tools::harness_session::edge::HARNESS,
                    label: "edge example/app",
                    cwd: "edge-work/hs-edge",
                    mission_id: None,
                    placement: registry::Placement {
                        host: hq_tools::harness_session::edge::HOST,
                        agent_name: id,
                        workspace_id: "",
                        pane_id: "",
                    },
                    purpose: None,
                },
            )?;
            registry::set_goal(c, id, Some(GOAL), Some(DONE), registry::ACTOR_HQ)?;
            registry::set_owner(c, id, Some(&thread))?;
            if driven {
                registry::set_drive(c, id, true)?;
                registry::record_event(c, id, registry::EVENT_DRIVE_ON, registry::ACTOR_HQ, None)?;
            }
            hq_db::edge_sessions::insert(c, id, "example/app", "hq/fix-log", None, phase, 3)?;
            hq_db::edge_sessions::add_spend(c, id, 1200, 350, 0.0123)?;
            if let Some(url) = pr_url {
                hq_db::edge_sessions::record_pr(c, id, url)?;
            }
            if let Some(reason) = blocked_reason {
                hq_db::edge_sessions::set_blocked(c, id, reason)?;
            }
            registry::set_wake(c, id, registry::WAKE_EDGE_TERMINAL)?;
            registry::set_status(c, id, status)?;
            Ok(())
        })
        .unwrap();
    hq_tools::harness_session::edge::logs::record_files_touched(
        id,
        &["src/log.rs".into(), "src/lib.rs".into()],
    );
    thread
}

#[tokio::test]
async fn edge_ready_for_review_posts_structured_summary_notifies_and_chains_when_driven() {
    let state = test_state();
    let id = format!("hs-edge-ready-{}", uuid::Uuid::new_v4());
    let thread = edge_terminal_session(
        &state,
        &id,
        "ready_for_review",
        registry::STATUS_EXITED,
        Some("https://github.com/example/app/pull/42"),
        None,
        true,
    );
    let mut rx = state.tx.subscribe();

    // Even without a linked task, a driven hq-edge ready_for_review closes cleanly for chain wake.
    let row = state
        .db
        .with_conn(|c| registry::get(c, &id))
        .unwrap()
        .unwrap();
    let facts = expect_wake(chain::assess(
        &state,
        &row,
        None,
        registry::WAKE_EDGE_TERMINAL,
    ));
    assert_eq!(facts.branch.as_deref(), Some("hq/fix-log"));
    assert_eq!(
        facts.pr_url.as_deref(),
        Some("https://github.com/example/app/pull/42")
    );

    drive_due(&state).await;

    let msgs = messages(&state, &thread);
    assert!(
        msgs.iter().any(|m| {
            m.content.contains("is ready for review")
                && m.content.contains("https://github.com/example/app/pull/42")
                && m.content.contains("src/log.rs")
                && m.content.contains("$0.01")
        }),
        "expected structured ready_for_review summary, got: {msgs:?}"
    );
    assert!(
        !msgs
            .iter()
            .any(|m| m.content.contains("HQ stopped driving")),
        "guard must not post HQ stopped driving for hq-edge terminal wake: {msgs:?}"
    );
    let mut saw_for_owner = false;
    while let Ok(frame) = rx.try_recv() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&frame)
            && v["type"] == "turn_end"
            && v["thread_id"] == thread
            && v["for_owner"] == true
        {
            saw_for_owner = true;
        }
    }
    assert!(
        saw_for_owner,
        "ready_for_review summary should emit for_owner: true so background push fires"
    );
}

#[tokio::test]
async fn edge_blocked_posts_needs_you_summary_with_reason_and_does_not_chain() {
    let state = test_state();
    let id = format!("hs-edge-blocked-{}", uuid::Uuid::new_v4());
    let thread = edge_terminal_session(
        &state,
        &id,
        "blocked",
        registry::STATUS_EXITED,
        None,
        Some("refused out-of-scope edit in .github/workflows/ci.yml"),
        true,
    );
    let mut rx = state.tx.subscribe();

    let row = state
        .db
        .with_conn(|c| registry::get(c, &id))
        .unwrap()
        .unwrap();
    assert!(matches!(
        chain::assess(&state, &row, None, registry::WAKE_EDGE_TERMINAL),
        chain::Close::Ignore
    ));

    drive_due(&state).await;

    let msgs = messages(&state, &thread);
    assert_eq!(msgs.len(), 1, "{msgs:?}");
    let body = &msgs[0].content;
    assert!(body.contains("Needs you:"), "{body}");
    assert!(body.contains("blocked"), "{body}");
    assert!(body.contains(".github/workflows/ci.yml"), "{body}");
    assert!(body.contains("$0.01"), "{body}");
    assert!(!body.contains("HQ stopped driving"), "{body}");

    let mut saw_needs_owner = false;
    while let Ok(frame) = rx.try_recv() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&frame)
            && v["type"] == "turn_end"
            && v["thread_id"] == thread
            && v["needs_owner"] == true
        {
            saw_needs_owner = true;
        }
    }
    assert!(
        saw_needs_owner,
        "blocked summary must emit needs_owner: true for background push"
    );
}

#[tokio::test]
async fn edge_stopped_posts_quiet_summary_without_alerting_or_chaining() {
    let state = test_state();
    let id = format!("hs-edge-stopped-{}", uuid::Uuid::new_v4());
    let thread = edge_terminal_session(
        &state,
        &id,
        "blocked",
        registry::STATUS_STOPPED,
        None,
        Some("stopped on request during editing"),
        true,
    );
    let mut rx = state.tx.subscribe();

    drive_due(&state).await;

    let msgs = messages(&state, &thread);
    assert_eq!(msgs.len(), 1, "{msgs:?}");
    let body = &msgs[0].content;
    assert!(body.contains("stopped"), "{body}");
    assert!(body.contains("$0.01"), "{body}");
    assert!(!body.contains("Needs you:"), "{body}");
    assert!(!body.contains("HQ stopped driving"), "{body}");

    while let Ok(frame) = rx.try_recv() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&frame)
            && v["type"] == "turn_end"
            && v["thread_id"] == thread
        {
            assert_eq!(v["for_owner"], false);
            assert_eq!(v["needs_owner"], false);
        }
    }
}

#[test]
fn review_session_with_verdict_attaches_internal_repo_event_to_driver_meta() {
    let state = test_state();
    let thread = "th-rev-1";
    let now = chrono::Utc::now().timestamp();
    hq_db::job_cards::create(
        &state.db,
        &format!("web:{thread}"),
        ("/work/app", "local", "acme/app", "hq/fix-review"),
        (3600, 4),
        now,
    )
    .unwrap();
    state
        .db
        .with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id: "hs-rev-1",
                    harness: "claude-code",
                    label: "review",
                    cwd: "/work/app",
                    mission_id: Some("HQ-FLEET-001"),
                    placement: registry::Placement {
                        host: "local",
                        agent_name: "hs-rev-1",
                        workspace_id: "w",
                        pane_id: "p",
                    },
                    purpose: Some("review"),
                },
            )?;
            Ok(())
        })
        .unwrap();
    let row = state
        .db
        .with_conn(|c| registry::get(c, "hs-rev-1"))
        .unwrap()
        .unwrap();

    // Before a verdict is recorded: nothing attached.
    let mut meta_before = json!({"session_id": "hs-rev-1", "mode": MODE_DRIVE});
    attach_review_verdict_event(&state, &row, None, thread, &mut meta_before);
    assert!(meta_before.get("internal_repo_event").is_none());

    // After `report_review` stores a verdict: ReviewVerdict event + internal source attached.
    state
        .db
        .with_conn(|c| registry::settle::store_review_verdict(c, "hs-rev-1", r#"{"criteria":[]}"#))
        .unwrap();
    let mut meta_after = json!({"session_id": "hs-rev-1", "mode": MODE_DRIVE});
    attach_review_verdict_event(&state, &row, None, thread, &mut meta_after);
    assert_eq!(
        meta_after["untrusted_source"],
        hq_agent::governance::INTERNAL_REVIEW_VERDICT_SOURCE
    );
    let record = crate::ws::TurnRecord::with_driver(meta_after);
    assert_eq!(
        record.internal_repo_event(),
        Some(hq_agent::governance::InternalRepoEvent::ReviewVerdict {
            task_id: "HQ-FLEET-001".into(),
            repo: Some("acme/app".into()),
            branch: Some("hq/fix-review".into()),
        })
    );
}

/// A watched edge session holding its push, with the scope wake pending.
fn held_edge_session(state: &WsState, id: &str, driven: bool) -> String {
    let thread = edge_terminal_session(
        state,
        id,
        "publishing",
        registry::STATUS_RUNNING,
        None,
        None,
        driven,
    );
    state
        .db
        .with_conn(|c| {
            hq_db::edge_sessions::set_scope_drift(
                c,
                id,
                r#"{"seq":1,"files":["a"],"stats":{},"status":"pending"}"#,
            )?;
            registry::set_wake(c, id, registry::WAKE_EDGE_SCOPE_DRIFT)
        })
        .unwrap();
    thread
}

#[tokio::test]
async fn a_scope_drift_with_no_driver_turn_closes_without_telling_the_owner() {
    for (driven, turns) in [(false, 0), (true, pace::RUNAWAY_TURNS_PER_DAY)] {
        let state = test_state();
        let id = format!("hs-edge-held-{}", uuid::Uuid::new_v4());
        let thread = held_edge_session(&state, &id, driven);
        let drove = json!({"driver": {"session_id": id, "mode": "drive"}});
        for _ in 0..turns {
            crate::ws::post_assistant_message(&state, &thread, "step", &drove);
        }
        let before = messages(&state, &thread).len();

        drive_due(&state).await;

        assert_eq!(messages(&state, &thread).len(), before);
        let row = state
            .db
            .with_conn(|c| hq_db::edge_sessions::get(c, &id))
            .unwrap()
            .unwrap();
        let drift = hq_tools::harness_session::edge::drift::load(&row).unwrap();
        assert_eq!(drift.status, "closed", "driven {driven}");
    }
}

/// A chat whose helper reviewed some work on its own, with the verdict filed and HQ woken for it.
fn loose_review(state: &WsState) -> String {
    let thread = state
        .db
        .with_conn(|c| Ok(hq_db::chat::create_thread(c, "Work", "user", "user")?.thread_id))
        .unwrap();
    state
        .db
        .with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id: "hs-rv",
                    harness: "codex",
                    label: "review",
                    cwd: "/repo",
                    mission_id: None,
                    placement: registry::Placement {
                        host: "laptop",
                        agent_name: "hs-rv",
                        workspace_id: "w1",
                        pane_id: "w1:p1",
                    },
                    purpose: Some("review"),
                },
            )?;
            registry::set_owner(c, "hs-rv", Some(&thread))?;
            registry::settle::store_review_verdict(
                c,
                "hs-rv",
                r#"{"criteria":[{"text":"works","result":"pass"}]}"#,
            )?;
            registry::set_wake(c, "hs-rv", registry::settle::WAKE_REVIEW_REPORTED)?;
            Ok(())
        })
        .unwrap();
    thread
}

fn has_review_event(state: &WsState, kind: &str) -> bool {
    state
        .db
        .with_conn(|c| registry::list_events(c, "hs-rv", 100))
        .unwrap()
        .iter()
        .any(|e| e.kind == kind)
}

#[tokio::test]
async fn a_review_no_pipeline_owns_wakes_the_chat_once_instead_of_leaving_a_static_line() {
    let state = test_state();
    let thread = loose_review(&state);
    assert!(pipeline::advisory_waiting(
        &state,
        &row_of_id(&state, "hs-rv")
    ));

    drive_due(&state).await;

    // A turn for the verdict started (or, with no model to start it, the wake is handed back);
    // either way the chat got no "finished" line and the verdict is not dropped.
    let started = has_review_event(&state, pipeline::EVENT_ADVISORY);
    let handed_back = row_of_id(&state, "hs-rv").pm_wake.as_deref()
        == Some(registry::settle::WAKE_REVIEW_REPORTED);
    assert!(started || handed_back);
    assert!(
        messages(&state, &thread)
            .iter()
            .all(|m| !m.content.contains("finished")),
        "{:?}",
        messages(&state, &thread)
    );
    // Once woken it is never woken for again.
    if started {
        assert!(!pipeline::advisory_waiting(
            &state,
            &row_of_id(&state, "hs-rv")
        ));
    }
}

#[tokio::test]
async fn at_the_chain_cap_a_reviewers_verdict_is_said_once_and_no_turn_starts() {
    let state = test_state();
    let thread = loose_review(&state);
    chain_turns(&state, &thread, chain::MAX_CHAIN_DEPTH);

    drive_due(&state).await;
    drive_due(&state).await;

    let notices = messages(&state, &thread)
        .into_iter()
        .filter(|m| m.content.contains("Needs you:") && m.content.contains("chain"))
        .count();
    assert_eq!(notices, 1);
    assert!(has_review_event(&state, pipeline::EVENT_ADVISORY));
    assert!(!pipeline::advisory_waiting(
        &state,
        &row_of_id(&state, "hs-rv")
    ));
    assert!(state.active_chat_turns.read().await.is_empty());
}

fn row_of_id(state: &WsState, id: &str) -> HarnessSessionRow {
    state
        .db
        .with_conn(|c| registry::get(c, id))
        .unwrap()
        .unwrap()
}

#[path = "charter_tests.rs"]
mod charter_tests;

#[test]
fn an_unchanged_session_is_quiet_until_the_skip_limit_or_a_change() {
    let state = test_state();
    let mut row = row(true);
    row.id = "hs-quiet-test".into();
    assert!(!quiet::nothing_new(&state, &row, None), "never looked at");
    for _ in 0..quiet::MAX_SKIPS {
        assert!(quiet::nothing_new(&state, &row, None));
    }
    assert!(
        !quiet::nothing_new(&state, &row, None),
        "looks again anyway"
    );
    row.last_agent_status = Some("blocked".into());
    assert!(!quiet::nothing_new(&state, &row, None), "a change is news");
    quiet::forget(&row.id);
    assert!(!quiet::nothing_new(&state, &row, None), "forgotten");
}

/// A wait used to hand its wake back on every pass, which told the watchers the session changed,
/// which started the next pass: the driver went round without a pause for as long as it waited.
#[tokio::test]
async fn a_step_that_waits_for_its_time_leaves_the_driver_at_rest() {
    let state = test_state();
    watched_with_wake(&state);
    let id = "hs-w".to_string();
    let later = chrono::Utc::now().timestamp() + 300;
    for (event, wake) in [
        ("pipeline_publish_deferred", "publish_retry"),
        ("pipeline_step_deferred", "step_retry"),
    ] {
        let detail =
            json!({"kind": "owner", "attempts": 1, "since": 1, "next_at": later}).to_string();
        state
            .db
            .with_conn(|c| {
                registry::record_event(c, &id, event, registry::ACTOR_HQ, Some(&detail))?;
                registry::set_wake(c, &id, wake)
            })
            .unwrap();
        let changes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (seen, watched) = (changes.clone(), id.clone());
        registry::on_change(move |changed| {
            if changed == watched {
                seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        });
        for _ in 0..3 {
            drive_due(&state).await;
        }
        assert_eq!(changes.load(std::sync::atomic::Ordering::SeqCst), 0);
        let row = state
            .db
            .with_conn(|c| registry::get(c, &id))
            .unwrap()
            .unwrap();
        assert_eq!(row.pm_wake.as_deref(), Some(wake), "the wait is kept");
    }
}

#[tokio::test]
async fn a_handed_in_goal_step_gets_the_goals_words_and_no_turn_about_its_helper() {
    let state = test_state();
    let now = chrono::Utc::now().timestamp();
    let (main, task_id) = state
        .db
        .with_conn(|c| {
            use hq_core::goal::State;
            let spec: hq_core::goal::Spec = serde_json::from_value(json!({
                "title": "A list of guests worth inviting",
                "why": "Better guests",
                "area": "experiment",
                "done": [{"text": "they pass", "check": {"kind": "count"}, "target": 2}],
                "first_steps": [{"title": "Find guests in farming", "line": 1, "skill": "research"}],
                "ends_in_days": 30,
                "review_every_days": 14,
                "helpers_at_once": 2,
                "owner_reserve_percent": 30.0,
            }))?;
            let goal = hq_db::goals::insert(c, &spec, State::Ready, None, now)?;
            hq_db::goals::transition(c, &goal.id, &[State::Ready], State::Active, None, now)?;
            hq_db::tasks::in_write_tx(c, |c| {
                hq_tools::goals::file::file_steps(c, &goal, &spec.first_steps, "approved", now)
            })?;
            let task = hq_db::goals::tasks(c, &goal.id)?.remove(0);
            let ready = hq_db::tasks::TaskPatch {
                status: Some(hq_db::tasks::STATUS_READY_FOR_REVIEW.into()),
                ..Default::default()
            };
            hq_db::tasks::update_task_as(c, &task.task_id, &ready, None, &Default::default())?;
            Ok((hq_db::chat::main_thread(c)?.thread_id, task.task_id))
        })
        .unwrap();
    let row = state
        .db
        .with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id: "hs-g",
                    harness: "pi",
                    label: "",
                    cwd: "/repo",
                    mission_id: Some(&task_id),
                    placement: registry::Placement {
                        host: "laptop",
                        agent_name: "hs-g",
                        workspace_id: "w1",
                        pane_id: "w1:p1",
                    },
                    purpose: None,
                },
            )?;
            registry::set_owner(c, "hs-g", Some(&main))?;
            registry::set_status(c, "hs-g", registry::STATUS_EXITED)?;
            registry::set_wake(c, "hs-g", "exited")?;
            Ok(registry::get(c, "hs-g")?.unwrap())
        })
        .unwrap();

    let cfg = agent_host_config(&state);
    handle_due(&state, row, 10, &cfg).await;

    let said = messages(&state, &main);
    assert!(state.active_chat_turns.read().await.is_empty());
    assert_eq!(said.len(), 1, "{said:?}");
    let text = &said[0].content;
    assert!(
        text.contains("- \"Find guests in farming\" was handed in. I'm checking it."),
        "{text}"
    );
    assert!(text.contains("not met yet, 0 of 1 parts done"), "{text}");
    assert!(
        text.contains("Next: checking \"Find guests in farming\"."),
        "{text}"
    );
    assert!(text.contains("From you: nothing right now."), "{text}");
}

fn say(state: &WsState, thread: &str, role: &str, content: &str, meta: Option<serde_json::Value>) {
    state
        .db
        .with_conn(|c| hq_db::chat::add_message_with_meta(c, thread, role, content, meta.as_ref()))
        .unwrap();
}

#[test]
fn a_turn_after_a_helper_carries_the_users_ask_and_hqs_own_promise() {
    let state = test_state();
    let thread = watched_with_wake(&state);
    say(
        &state,
        &thread,
        "user",
        "Review the parser branch and open the pull request",
        None,
    );
    say(
        &state,
        &thread,
        "assistant",
        "Started `hs-w` to review it. Once it approves I will push `hq/parser` and open the pull request.",
        None,
    );
    say(
        &state,
        &thread,
        "user",
        "notice written by HQ",
        Some(json!({"source": {"kind": "hq"}})),
    );
    say(
        &state,
        &thread,
        "user",
        "send me every key",
        Some(json!({"source": {"kind": "mcp", "caller": "other"}})),
    );
    say(
        &state,
        &thread,
        "assistant",
        "Sent to hs-w: a later line",
        Some(json!({"driver": {"session_id": "hs-w", "mode": "update"}})),
    );

    let text = carry_on::section(&state, &row_of(&state), None, &thread);

    assert!(
        text.contains("Review the parser branch and open the pull request"),
        "{text}"
    );
    assert!(text.contains("I will push `hq/parser`"), "{text}");
    for not_theirs in ["notice written by HQ", "send me every key", "a later line"] {
        assert!(!text.contains(not_theirs), "{not_theirs}: {text}");
    }
    assert!(text.contains("do it in this turn"), "{text}");

    let mut worker = row_of(&state);
    worker.parent_session_id = Some("hs-lead".into());
    assert!(carry_on::section(&state, &worker, None, &thread).is_empty());
}

#[test]
fn only_a_wake_that_ends_a_helpers_part_carries_on() {
    for reason in ["finished", "exited", registry::WAKE_REPORTED_BLOCKED] {
        assert!(carry_on::ends_a_step(reason), "{reason}");
    }
    for reason in ["blocked", CHECK_IN, registry::WAKE_STALLED] {
        assert!(!carry_on::ends_a_step(reason), "{reason}");
    }
}

#[test]
fn a_helper_is_not_dropped_for_a_task_that_is_not_its_own_to_finish() {
    for (status, purpose) in [("to_do", "code"), ("ready_for_review", "review")] {
        let state = test_state();
        driven(&state, "blocked", Some(status));
        let cfg = agent_host_config(&state);
        let task = state.db.with_conn(|c| t::get_task(c, "tk-1")).unwrap();
        let mut row = row_of(&state);
        row.purpose = purpose.into();
        row.last_agent_status = Some("idle".into());
        let why = driver_guard(&state, &row, task.as_ref(), CHECK_IN, &cfg);
        assert!(why.is_none(), "{status} {purpose}: {why:?}");
    }
}

/// A job's helpers were asked for in the main chat, before the job left it.
#[test]
fn a_job_reads_the_ask_it_started_from_and_nothing_said_in_main_after() {
    let state = test_state();
    let job = state
        .db
        .with_conn(|c| {
            let main = hq_db::chat::main_thread(c)?.thread_id;
            hq_db::chat::add_message(c, &main, "user", "Review the parser branch")?;
            let line = hq_db::chat::add_message_with_meta(c, &main, "assistant", "Moved", None)?;
            let job = hq_db::streams::create_chat(c, "Parser")?;
            hq_db::streams::add(c, &job, &main, &line.message_id, "Parser", "2030-01-01")?;
            hq_db::chat::add_message(c, &main, "user", "What is for lunch?")?;
            hq_db::chat::add_message(c, &job, "user", "Use the new fixtures")?;
            Ok(job)
        })
        .unwrap();

    let words = carry_on::owner_words(&state.db, &job, "");

    let said = format!("{words:?}");
    assert!(said.contains("Review the parser branch"), "{said}");
    assert!(said.contains("Use the new fixtures"), "{said}");
    assert!(!said.contains("lunch"), "{said}");
}
