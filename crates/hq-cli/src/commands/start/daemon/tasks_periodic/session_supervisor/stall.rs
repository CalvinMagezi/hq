//! Stuck helpers. The host reports `blocked` for a dialog it can read and `done` for a finished
//! turn; a helper at any other prompt (one HQ has no pattern for, a command that hung, an agent
//! waiting for a key) shows as `working`, `idle` or `unknown` and nothing noticed it. This watches
//! what the screen looks like, and when a live session that is neither blocked nor finished shows
//! the same screen for `agent_host.stall_minutes`, it says so once: the chat that watches the
//! session gets a wake, a helper with no chat reaches the owner's inbox.
//!
//! The memory is this process's own, never stored: a restarted daemon starts the clock again, so
//! a stall is told a little late rather than twice. A moving spinner or timer changes the screen
//! and so reads as progress; this finds stillness, not slowness.

use super::*;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{LazyLock, Mutex};

/// What the last sweeps saw of one session's screen.
struct Watch {
    hash: u64,
    since: Instant,
    /// The stall of this unchanged screen was already told.
    told: bool,
}

static WATCHES: LazyLock<Mutex<HashMap<String, Watch>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn fingerprint(screen: &str) -> u64 {
    let mut h = DefaultHasher::new();
    // Trailing blanks and a cursor line change nothing a person would call progress.
    for line in screen.lines() {
        line.trim_end().hash(&mut h);
    }
    h.finish()
}

/// What one look at a session did.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Look {
    /// Nothing to say.
    Quiet,
    /// The screen has stood still for `after` and this is the first time it is told.
    Stalled(Duration),
    /// A stall that was told is over: the screen moved.
    Recovered,
}

/// Whether a status can be a stall at all. A blocked or finished session has its own alert, and a
/// session still starting has not drawn its prompt yet.
fn can_stall(agent: &AgentInfo) -> bool {
    !agent.launch_pending
        && !agent.exited
        && matches!(
            agent.status,
            AgentStatus::Working | AgentStatus::Idle | AgentStatus::Unknown
        )
}

/// The pure step: remember `screen` for `id` at `now` and say what changed.
fn observe(
    map: &mut HashMap<String, Watch>,
    id: &str,
    screen: &str,
    stallable: bool,
    now: Instant,
    after: Duration,
) -> Look {
    if !stallable || screen.trim().is_empty() {
        // Whatever it was doing, the stall (if any) ended with it.
        return match map.remove(id) {
            Some(w) if w.told => Look::Recovered,
            _ => Look::Quiet,
        };
    }
    let hash = fingerprint(screen);
    let Some(watch) = map.get_mut(id) else {
        map.insert(
            id.to_string(),
            Watch {
                hash,
                since: now,
                told: false,
            },
        );
        return Look::Quiet;
    };
    if watch.hash != hash {
        let was_told = watch.told;
        *watch = Watch {
            hash,
            since: now,
            told: false,
        };
        return if was_told {
            Look::Recovered
        } else {
            Look::Quiet
        };
    }
    let still = now.saturating_duration_since(watch.since);
    if !watch.told && still >= after {
        watch.told = true;
        return Look::Stalled(still);
    }
    Look::Quiet
}

/// Starts the clock again on the same screen: it was spoken to, and if it still does not move the
/// next look that finds it still is told.
fn give_time(id: &str) {
    if let Some(watch) = WATCHES.lock().ok().as_mut().and_then(|m| m.get_mut(id)) {
        watch.since = Instant::now();
        watch.told = false;
    }
}

/// Forget a session that is gone.
pub(super) fn forget(id: &str) {
    if let Ok(mut map) = WATCHES.lock() {
        map.remove(id);
    }
}

/// An idle helper that already finished a turn is parked, not stuck: it waits for the next
/// instruction and its screen never changes. Only one that never finished one counts.
fn parked_after_finishing(
    db: &Database,
    row: &registry::HarnessSessionRow,
    agent: &AgentInfo,
) -> bool {
    if agent.status != AgentStatus::Idle {
        return false;
    }
    let id = row.id.clone();
    db.with_conn(move |c| registry::list_events(c, &id, 500))
        .map(|events| events.iter().any(|e| e.kind == "finished"))
        .unwrap_or(true)
}

/// What a helper that sat still is told once, in HQ's own words (never the screen's): the one
/// concrete redirect before the owner hears of it.
const REDIRECT: &str = "HQ check: your screen has not changed for a while. If a command is hanging, stop it and try another way. If something outside your reach is in the way, say exactly what you need (call report_blocked if you have it). Otherwise carry on with the next step of your goal and say what you did.";

/// Redirects one session may be sent in its life.
const MAX_REDIRECTS: usize = 1;

fn redirects_sent(db: &Database, id: &str) -> usize {
    let id = id.to_string();
    db.with_conn(move |c| registry::list_events(c, &id, 500))
        .map(|events| events.iter().filter(|e| e.kind == "stall_redirect").count())
        .unwrap_or(MAX_REDIRECTS)
}

/// A helper at its own prompt that never finished a turn can be spoken to; one in the middle of
/// a command or at a dialog cannot be, and is told to the owner at once.
fn can_redirect(agent: &AgentInfo) -> bool {
    agent.status == AgentStatus::Idle
}

/// Sends the redirect. Whether it went is what the caller needs; a host that refuses (the agent
/// is blocked at a dialog) or cannot be reached counts as not sent.
async fn redirect(
    db: &Database,
    row: &registry::HarnessSessionRow,
    still: Duration,
    resolve: &HostResolver,
) -> bool {
    let (resolve, agent) = (resolve.clone(), row.agent_name.clone());
    let host_name = row.host.clone();
    let sent = tokio::task::spawn_blocking(move || {
        let host = (resolve.as_ref())(&host_name).ok()?;
        host.submit(&agent, REDIRECT).ok()
    })
    .await
    .ok()
    .flatten()
    .is_some();
    if sent {
        record_event(
            db,
            &row.id,
            "stall_redirect",
            serde_json::json!({ "minutes": still.as_secs() / 60 }),
        );
        tracing::info!(session = %row.id, "session-supervisor: a stalled helper was sent one redirect");
    }
    sent
}

/// Look at one live session this sweep and act on a stall or its end.
pub(super) async fn check(
    db: &Database,
    row: &registry::HarnessSessionRow,
    agent: &AgentInfo,
    screen: &str,
    after: Option<Duration>,
    cfg: Option<&HqConfig>,
    resolve: &HostResolver,
) {
    let Some(after) = after else { return };
    let stallable = can_stall(agent) && !parked_after_finishing(db, row, agent);
    let look = match WATCHES.lock() {
        Ok(mut map) => observe(&mut map, &row.id, screen, stallable, Instant::now(), after),
        Err(_) => return,
    };
    match look {
        Look::Quiet => {}
        Look::Recovered => {
            let _ = hq_db::value_items::retire_waiting_numbered(
                db,
                &hq_db::dialog_alerts::stalled_prefix(&row.id),
            );
        }
        Look::Stalled(still) => {
            let mut tried = None;
            // A lane that cannot sign in or ran out sits still too, and typing a prompt into a login
            // screen only makes it worse: look at the screen before any redirect.
            let failure = hq_tools::harness_session::failover::classify(screen);
            let mut redirectable = failure.is_none();
            let acts = cfg
                .is_some_and(|c| c.agent_host.failover.enabled && c.agent_host.failover.on_stall);
            if let Some(failure) = failure.as_ref().filter(|_| acts) {
                // Move the work when HQ can show nothing was done, and otherwise say so.
                match super::failover::try_move(db, cfg, row, failure, resolve).await {
                    super::failover::Tried::Moved | super::failover::Tried::Pending => return,
                    super::failover::Tried::Declined(why) => tried = Some(why),
                    // A broad phrase after real work is ordinary output, so the helper may be nudged.
                    super::failover::Tried::Worked => redirectable = failure.broad,
                }
            }
            if redirectable
                && acts
                && can_redirect(agent)
                && redirects_sent(db, &row.id) < MAX_REDIRECTS
                && redirect(db, row, still, resolve).await
            {
                give_time(&row.id);
                return;
            }
            tell(db, row, agent, screen, still, tried.as_deref());
        }
    }
}

fn tell(
    db: &Database,
    row: &registry::HarnessSessionRow,
    agent: &AgentInfo,
    screen: &str,
    still: Duration,
    tried: Option<&str>,
) {
    let minutes = still.as_secs() / 60;
    record_event(
        db,
        &row.id,
        "stalled",
        serde_json::json!({ "minutes": minutes, "status": agent.status.as_str() }),
    );
    tracing::info!(session = %row.id, minutes, status = agent.status.as_str(), "session-supervisor: screen unchanged, session may be stuck");
    // Whoever started it is waiting for it, and a team that hears once, when it has settled, never
    // settles while this one sits. Told as a block is: a monitor watching for blocks means this too.
    let event = format!("may be stuck: its screen has not changed for {minutes} minutes");
    let excerpt = tail_excerpt(screen, MAX_TAIL_BYTES);
    if row.parent_session_id.is_some()
        && let Err(e) = hq_tools::a2a::report_to_parent(db, row, &event, &excerpt)
    {
        tracing::warn!(session = %row.id, error = %e, "session-supervisor: could not tell the lead about the stall");
    }
    report_to_observers(db, row, "blocked", &event, &excerpt);
    if hand_to_chat(db, row, registry::WAKE_STALLED) {
        return;
    }
    // Nobody watches it: the owner decides, with what it last showed.
    let episode = chrono::Utc::now().timestamp() - still.as_secs() as i64;
    let label = session_label(row);
    let redirected = redirects_sent(db, &row.id) > 0;
    let diagnosis = match (tried, redirected) {
        (Some(why), _) => super::failover::declined_line(why),
        (None, true) => " HQ already sent it one redirect and the screen did not move.".to_string(),
        (None, false) => String::new(),
    };
    let item = ValueItem::new(
        "session-supervisor",
        ValueKind::ActionNeeded,
        format!("Harness session '{label}' may be stuck"),
        format!(
            "Session {} on {} has shown the same screen for {minutes} minutes and is not at a prompt HQ can read. It may wait for a key, or a command may have hung:\n{OUTPUT_OPEN}\n{}\n{OUTPUT_CLOSE}\nRead it with `harness_session_logs`, press a key with `harness_session_send`, or end it with `harness_session_stop`.{diagnosis}",
            row.id,
            row.host,
            last_lines(screen, BLOCKED_EXCERPT_LINES)
        ),
    )
    .with_dedup_key(format!("{}{episode}", hq_db::dialog_alerts::stalled_prefix(&row.id)))
    .with_link(session_page(&row.id))
    .owner_only(true);
    let _ = hq_db::value_items::emit(db, &item);
}

#[cfg(test)]
mod tests {
    use super::*;

    const AFTER: Duration = Duration::from_secs(600);

    fn step(
        map: &mut HashMap<String, Watch>,
        screen: &str,
        stallable: bool,
        t0: Instant,
        secs: u64,
    ) -> Look {
        observe(
            map,
            "s",
            screen,
            stallable,
            t0 + Duration::from_secs(secs),
            AFTER,
        )
    }

    #[test]
    fn a_screen_that_stands_still_is_told_once_after_the_limit() {
        let (mut map, t0) = (HashMap::new(), Instant::now());
        assert_eq!(step(&mut map, "Press Enter\n", true, t0, 0), Look::Quiet);
        assert_eq!(step(&mut map, "Press Enter\n", true, t0, 599), Look::Quiet);
        assert_eq!(
            step(&mut map, "Press Enter\n", true, t0, 600),
            Look::Stalled(AFTER)
        );
        assert_eq!(step(&mut map, "Press Enter\n", true, t0, 900), Look::Quiet);
    }

    #[test]
    fn a_screen_that_moves_restarts_the_clock_and_ends_a_told_stall() {
        let (mut map, t0) = (HashMap::new(), Instant::now());
        step(&mut map, "a", true, t0, 0);
        assert_eq!(step(&mut map, "b", true, t0, 500), Look::Quiet);
        assert_eq!(step(&mut map, "b", true, t0, 1099), Look::Quiet);
        assert!(matches!(
            step(&mut map, "b", true, t0, 1100),
            Look::Stalled(_)
        ));
        assert_eq!(step(&mut map, "c", true, t0, 1200), Look::Recovered);
        assert_eq!(step(&mut map, "c", true, t0, 1300), Look::Quiet);
    }

    #[test]
    fn a_session_that_blocks_or_finishes_is_not_counted_and_ends_a_told_stall() {
        let (mut map, t0) = (HashMap::new(), Instant::now());
        step(&mut map, "a", true, t0, 0);
        assert!(matches!(
            step(&mut map, "a", true, t0, 700),
            Look::Stalled(_)
        ));
        assert_eq!(step(&mut map, "a", false, t0, 800), Look::Recovered);
        // Back to stallable with the same screen: the clock starts over, it is not told at once.
        assert_eq!(step(&mut map, "a", true, t0, 801), Look::Quiet);
    }

    #[test]
    fn an_empty_screen_says_nothing() {
        let (mut map, t0) = (HashMap::new(), Instant::now());
        assert_eq!(step(&mut map, "  \n", true, t0, 0), Look::Quiet);
        assert_eq!(step(&mut map, "  \n", true, t0, 9000), Look::Quiet);
    }

    #[test]
    fn trailing_blanks_do_not_count_as_movement() {
        assert_eq!(fingerprint("x  \ny\n"), fingerprint("x\ny"));
        assert_ne!(fingerprint("x\ny"), fingerprint("x\nz"));
    }
}
