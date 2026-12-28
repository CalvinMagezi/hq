//! Bounds on `harness_session_spawn` calls that join no team: how many such sessions may run,
//! how many may start per hour, and whether a used-up hard budget stops a start. Team starts
//! have their own limits (`session_policy::check_tree_limits`).

use std::sync::Arc;

use anyhow::{Result, bail};
use hq_core::config::{Budget, BudgetAction, BudgetScope, BudgetsConfig, SpawnLimitsConfig};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use hq_db::usage_ledger::{period_bounds, scope_spend};
use tracing::warn;

use crate::session_policy::RATE_WINDOW_MINUTES;

/// Starts that passed the check and have not yet written their session row. The lock is held only
/// to check and add one, never across a folder approval or a launch, so a slow start cannot
/// stall another one.
static PENDING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// A slot claimed by a start that passed the limits. Dropped once the start's row is written
/// (or the start failed), after which the row itself is what counts.
#[derive(Debug)]
pub struct Reservation(String);

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = pending.iter().position(|h| *h == self.0) {
            pending.swap_remove(at);
        }
    }
}

/// Checks the limits counting starts still in flight, and claims a slot atomically. A start a
/// limit refuses is not a dead end: the owner gets one card to allow this one start, and the same
/// call made again after their yes goes through (`ask`). Without a yes it fails with what is
/// waiting, never with a bare refusal.
pub fn reserve(
    db: &Arc<Database>,
    limits: &SpawnLimitsConfig,
    budgets: &BudgetsConfig,
    harness: &str,
    now: i64,
) -> Result<Reservation> {
    reserve_for(db, limits, budgets, harness, now, None)
}

/// [`reserve`] for a start a chat asked for (`call`: the spawn call's arguments). When the owner
/// can be reached through that chat the refused call is parked with the card, so the owner's yes
/// resumes the chat and the start is made again, with no message typed by the owner.
pub fn reserve_for(
    db: &Arc<Database>,
    limits: &SpawnLimitsConfig,
    budgets: &BudgetsConfig,
    harness: &str,
    now: i64,
    call: Option<&serde_json::Value>,
) -> Result<Reservation> {
    let refused = match claim(db, limits, budgets, harness, now)? {
        Ok(slot) => return Ok(slot),
        Err(refusal) => refusal,
    };
    // How many may run is HQ's to judge while the owner skips permissions; a used-up budget is
    // money, and stays theirs.
    if hq_tool_api::skip_permissions::on() && !refused.kind.starts_with(BUDGET_KIND) {
        return Ok(claim_unchecked(harness));
    }
    match ask(db, &refused, call)? {
        Answer::Allowed => Ok(claim_unchecked(harness)),
        Answer::Waiting if parked_scope(call).is_some() => bail!(
            "{} The owner has been asked on a card in their inbox whether to allow this one start. The start is parked: when they answer, HQ continues this chat and you will be asked to make the same harness_session_spawn call again. Carry on with whatever does not depend on it.",
            refused.message
        ),
        Answer::Waiting => bail!(
            "{} The owner has been asked on a card in their inbox whether to allow this one start; call harness_session_spawn again with the same arguments after they answer.",
            refused.message
        ),
        Answer::Declined => bail!(
            "{} The owner was asked and said no, so this start did not happen.",
            refused.message
        ),
    }
}

/// Like [`reserve`] with no card: a refusal is only an inbox note. For tests of the limits.
#[cfg(test)]
fn reserve_plain(
    db: &Arc<Database>,
    limits: &SpawnLimitsConfig,
    budgets: &BudgetsConfig,
    harness: &str,
    now: i64,
) -> Result<Reservation> {
    match claim(db, limits, budgets, harness, now)? {
        Ok(slot) => Ok(slot),
        Err(refusal) => {
            notify(db, &refusal);
            bail!("{}", refusal.message)
        }
    }
}

/// The limits' answer: a slot, or the rule that refuses (not yet reported anywhere).
fn claim(
    db: &Arc<Database>,
    limits: &SpawnLimitsConfig,
    budgets: &BudgetsConfig,
    harness: &str,
    now: i64,
) -> Result<std::result::Result<Reservation, Refusal>> {
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let in_lane = pending.iter().filter(|h| *h == harness).count();
    let inflight = InFlight {
        all: pending.len(),
        in_lane,
    };
    if let Some(refusal) = refusal(db, limits, budgets, harness, now, inflight)? {
        return Ok(Err(refusal));
    }
    pending.push(harness.to_string());
    Ok(Ok(Reservation(harness.to_string())))
}

/// A slot the owner allowed past the limits.
fn claim_unchecked(harness: &str) -> Reservation {
    PENDING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(harness.to_string());
    Reservation(harness.to_string())
}

const APPROVAL_PREFIX: &str = "spawn-limit-ok:";
const BUDGET_KIND: &str = "budget:";
const MAX_WAITING: i64 = 4;
const REQUEST_TTL_HOURS: i64 = 12;

enum Answer {
    Allowed,
    Waiting,
    Declined,
}

/// Spends the owner's yes for this rule, or files one card and says to wait. One yes allows one
/// start; the card stays until answered or expired, so a retry never files a second one.
fn ask(db: &Database, r: &Refusal, call: Option<&serde_json::Value>) -> Result<Answer> {
    use hq_db::value_items::{self, ApprovalGate, RequestState};
    let key = format!("{APPROVAL_PREFIX}{}", r.kind);
    match value_items::approval_gate(db, &key)? {
        ApprovalGate::Run => Ok(Answer::Allowed),
        ApprovalGate::Pending(RequestState::Declined) => Ok(Answer::Declined),
        ApprovalGate::Pending(RequestState::Wait) => Ok(Answer::Waiting),
        ApprovalGate::Pending(RequestState::Ask) => {
            if value_items::count_waiting_with_prefix(db, APPROVAL_PREFIX)? >= MAX_WAITING {
                // Enough cards wait already; the refusal's inbox note still says why.
                notify(db, r);
                return Ok(Answer::Waiting);
            }
            let mut item = ValueItem::new(
                ALERT_SOURCE,
                ValueKind::ActionNeeded,
                format!("Allow one more session start? {}", r.title),
                format!(
                    "HQ stopped a coding session from starting: {} Approving lets exactly one start through now; the limit itself stays as it is (change it in agent_host.spawn_limits or budgets). Dismiss to keep it stopped.",
                    r.message
                ),
            )
            .with_dedup_key(key.clone())
            .owner_only(true);
            item.expires_at = Some(chrono::Utc::now() + chrono::Duration::hours(REQUEST_TTL_HOURS));
            hq_db::approval_requests::file(db, &item)?;
            park_the_call(db, &key, &item, call);
            Ok(Answer::Waiting)
        }
    }
}

/// The chat a spawn call belongs to when it can be resumed (`web:<thread>`, set by governance and
/// never by the model).
fn parked_scope(call: Option<&serde_json::Value>) -> Option<&str> {
    let scope = call?
        .get(crate::harness_session::job_card::SCOPE_ARG)?
        .as_str()?;
    (scope.starts_with("web:") && scope != "web:new").then_some(scope)
}

/// Parks the refused start under the card's own key, so the owner's answer resumes the chat the
/// same way an approval of any other call does (`hq-web` `owner_resume`). The call is parked
/// without the runtime's keys. A failure only costs the automatic resume: the card still works.
fn park_the_call(db: &Database, key: &str, item: &ValueItem, call: Option<&serde_json::Value>) {
    let (Some(scope), Some(call)) = (parked_scope(call), call) else {
        return;
    };
    let mut held = call.clone();
    if let Some(map) = held.as_object_mut() {
        map.retain(|k, _| !k.starts_with("_hq_"));
    }
    let Ok(args_json) = serde_json::to_string(&held) else {
        return;
    };
    let expires = item.expires_at.map_or(
        chrono::Utc::now().timestamp() + REQUEST_TTL_HOURS * SECS_PER_HOUR,
        |at| at.timestamp(),
    );
    if let Err(e) = hq_db::parked_calls::park(
        db,
        scope,
        key,
        "harness_session_spawn",
        &args_json,
        false,
        expires,
    ) {
        warn!(%e, "spawn limit: parking the refused start failed");
    }
}

/// Starts that passed the check and have not written their row yet.
#[derive(Clone, Copy)]
struct InFlight {
    all: usize,
    in_lane: usize,
}

#[cfg(test)]
const TEST_HARNESS: &str = "claude-code";
const SECS_PER_HOUR: i64 = 3600;
const HARNESS_ORIGIN: &str = "harness";
const ALERT_SOURCE: &str = "spawn-limits";

/// `check_with_pending` with no starts in flight, for tests.
#[cfg(test)]
fn check(
    db: &Arc<Database>,
    limits: &SpawnLimitsConfig,
    budgets: &BudgetsConfig,
    now: i64,
) -> Result<()> {
    check_with_pending(
        db,
        limits,
        budgets,
        TEST_HARNESS,
        now,
        InFlight { all: 0, in_lane: 0 },
    )
}

#[cfg(test)]
fn check_with_pending(
    db: &Arc<Database>,
    limits: &SpawnLimitsConfig,
    budgets: &BudgetsConfig,
    harness: &str,
    now: i64,
    pending: InFlight,
) -> Result<()> {
    let refusal = match refusal(db, limits, budgets, harness, now, pending) {
        Ok(None) => return Ok(()),
        Ok(Some(r)) => r,
        Err(e) => return Err(e),
    };
    notify(db, &refusal);
    bail!("{}", refusal.message);
}

struct Refusal {
    /// Which rule, without the hour, so a card for it is asked once while it waits.
    kind: String,
    message: String,
    title: String,
    dedup_key: String,
}

fn refusal(
    db: &Arc<Database>,
    limits: &SpawnLimitsConfig,
    budgets: &BudgetsConfig,
    harness: &str,
    now: i64,
    pending: InFlight,
) -> Result<Option<Refusal>> {
    let all = pending.all as i64;
    let hour = now / SECS_PER_HOUR;
    let (live, recent) = db.with_conn(|c| {
        Ok((
            registry::count_active_unparented(c)? + all,
            registry::count_unparented_started_since(c, RATE_WINDOW_MINUTES)? + all,
        ))
    })?;
    if let Some(refusal) = lane_refusal(db, limits, harness, hour, pending.in_lane)? {
        return Ok(Some(refusal));
    }
    let max_live = limits.live_sessions();
    if live >= max_live as i64 {
        return Ok(Some(Refusal {
            kind: "live".into(),
            message: format!(
                "{live} sessions outside a team are already active (at most {max_live}, agent_host.spawn_limits.max_live_sessions); stop one or wait for one to finish"
            ),
            title: "Session start refused: too many running".into(),
            dedup_key: format!("spawn-limit:live:{hour}"),
        }));
    }
    let per_hour = limits.spawns_per_hour();
    if recent >= per_hour {
        return Ok(Some(Refusal {
            kind: "rate".into(),
            message: format!(
                "rate limit: at most {per_hour} sessions outside a team may start per {RATE_WINDOW_MINUTES} minutes (agent_host.spawn_limits.max_spawns_per_hour)"
            ),
            title: "Session start refused: hourly limit reached".into(),
            dedup_key: format!("spawn-limit:rate:{hour}"),
        }));
    }
    exhausted_budget(db, limits, budgets, now)
}

/// A harness whose own live cap is reached, so the caller can route the work to another lane.
fn lane_refusal(
    db: &Arc<Database>,
    limits: &SpawnLimitsConfig,
    harness: &str,
    hour: i64,
    in_flight: usize,
) -> Result<Option<Refusal>> {
    let Some(cap) = limits.live_for_harness(harness) else {
        return Ok(None);
    };
    // Sessions are stored under the name they were asked for, so both names of a lane count.
    let canon = hq_core::harness_alias::canonical_name(harness);
    let live = db
        .with_conn(registry::count_active_unparented_by_harness)?
        .iter()
        .filter(|(name, _)| hq_core::harness_alias::canonical_name(name) == canon)
        .map(|(_, n)| n)
        .sum::<i64>()
        + in_flight as i64;
    if live < cap as i64 {
        return Ok(None);
    }
    Ok(Some(Refusal {
        kind: format!("lane:{harness}"),
        message: format!(
            "lane {harness} is full: {live} sessions active (at most {cap}, agent_host.spawn_limits.max_live_per_harness); route this to another lane or wait for one to finish"
        ),
        title: format!("Session start refused: {harness} lane full"),
        dedup_key: format!("spawn-limit:lane:{harness}:{hour}"),
    }))
}

/// A hard budget that covers harness spend and is used up. Soft budgets never stop a start.
fn exhausted_budget(
    db: &Arc<Database>,
    limits: &SpawnLimitsConfig,
    budgets: &BudgetsConfig,
    now: i64,
) -> Result<Option<Refusal>> {
    for budget in budgets.enforceable().into_iter().filter(|b| {
        b.action == BudgetAction::Block && covers_harness(&b.scope, limits.count_harness_in_global)
    }) {
        let (start, end) = period_bounds(budget.period, now);
        let spent = spent_with_harness(db, budget, start, end)?;
        if spent < budget.limit_usd {
            continue;
        }
        let resets = chrono::DateTime::from_timestamp(end, 0).map_or_else(
            || end.to_string(),
            |t| t.format("%Y-%m-%d %H:%M UTC").to_string(),
        );
        return Ok(Some(Refusal {
            kind: format!("{BUDGET_KIND}{}", budget.name),
            message: format!(
                "budget '{}' is used up (${spent:.2} of ${:.2}); no session starts until it resets at {resets}",
                budget.name, budget.limit_usd
            ),
            title: format!("Session start refused: budget '{}' is used up", budget.name),
            dedup_key: format!("spawn-limit:budget:{}:{start}", budget.name),
        }));
    }
    Ok(None)
}

fn covers_harness(scope: &BudgetScope, count_global: bool) -> bool {
    match scope {
        BudgetScope::Origin(o) => o == HARNESS_ORIGIN,
        BudgetScope::Global => count_global,
        BudgetScope::Provider(_) | BudgetScope::Model(_) => false,
    }
}

/// The ledger leaves harness calls out of a global sum, so a global budget adds them back.
fn spent_with_harness(db: &Arc<Database>, budget: &Budget, start: i64, end: i64) -> Result<f64> {
    db.with_conn(|c| {
        let mut spent = scope_spend(c, &budget.scope, start, end)?;
        if budget.scope == BudgetScope::Global {
            let harness = BudgetScope::Origin(HARNESS_ORIGIN.into());
            spent += scope_spend(c, &harness, start, end)?;
        }
        Ok(spent)
    })
}

fn notify(db: &Database, r: &Refusal) {
    let item = ValueItem::new(
        ALERT_SOURCE,
        ValueKind::Fyi,
        r.title.clone(),
        r.message.clone(),
    )
    .with_dedup_key(r.dedup_key.clone());
    if let Err(e) = hq_db::value_items::emit(db, &item) {
        warn!(error = %e, "spawn refusal could not be recorded in the inbox");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::harness_sessions_registry::{NewSession, Placement};
    use hq_db::task_outcomes::{TaskOutcome, insert};

    const NOW_HOUR_SECS: i64 = 1_800_000_000;

    fn add_session(db: &Database, id: &str) {
        add_session_as(db, id, "claude-code");
    }

    fn add_session_as(db: &Database, id: &str, harness: &str) {
        db.with_conn(|c| {
            registry::insert(
                c,
                &NewSession {
                    id,
                    harness,
                    label: "",
                    cwd: "/tmp",
                    mission_id: None,
                    placement: Placement {
                        host: "local",
                        agent_name: id,
                        workspace_id: "w",
                        pane_id: "p",
                    },
                    purpose: None,
                },
            )
        })
        .unwrap();
    }

    fn limits(live: u32, per_hour: u32) -> SpawnLimitsConfig {
        SpawnLimitsConfig {
            max_live_sessions: live,
            max_spawns_per_hour: per_hour,
            count_harness_in_global: false,
            max_live_per_harness: Default::default(),
            brain_meter_cap: true,
            ..SpawnLimitsConfig::default()
        }
    }

    fn spend(db: &Database, origin: &str, usd: f64, at: i64) {
        let mut o = TaskOutcome::now("s", 0, "m", "p", "chat");
        o.cost_usd = usd;
        o.origin = origin.into();
        o.recorded_at = at;
        db.with_conn(|c| insert(c, &o)).unwrap();
    }

    fn budgets(yaml: &str) -> BudgetsConfig {
        serde_yaml::from_str(yaml).unwrap()
    }

    fn inbox_count(db: &Database) -> usize {
        hq_db::value_items::list_by_state(db, hq_core::types::ValueState::Pending)
            .unwrap()
            .iter()
            .filter(|i| i.source_task == ALERT_SOURCE)
            .count()
    }

    #[test]
    fn default_config_lets_a_normal_start_through() {
        let db = Arc::new(Database::open_memory().unwrap());
        add_session(&db, "a");
        let d = SpawnLimitsConfig::default();
        check(&db, &d, &BudgetsConfig::default(), NOW_HOUR_SECS).unwrap();
    }

    #[test]
    fn live_cap_refuses_at_the_cap_and_passes_below_it() {
        let db = Arc::new(Database::open_memory().unwrap());
        add_session(&db, "a");
        check(
            &db,
            &limits(2, 100),
            &BudgetsConfig::default(),
            NOW_HOUR_SECS,
        )
        .unwrap();
        add_session(&db, "b");
        let err = check(
            &db,
            &limits(2, 100),
            &BudgetsConfig::default(),
            NOW_HOUR_SECS,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("max_live_sessions"), "{err}");
    }

    #[test]
    fn idle_and_done_sessions_do_not_count_toward_the_live_cap_but_working_ones_do() {
        let db = Arc::new(Database::open_memory().unwrap());
        for (id, status) in [("a", "idle"), ("b", "done"), ("c", "idle")] {
            add_session(&db, id);
            db.with_conn(|c| registry::set_seen(c, id, status)).unwrap();
        }
        check(
            &db,
            &limits(1, 100),
            &BudgetsConfig::default(),
            NOW_HOUR_SECS,
        )
        .unwrap();
        for (id, status) in [("w", "working"), ("x", "blocked")] {
            add_session(&db, id);
            db.with_conn(|c| registry::set_seen(c, id, status)).unwrap();
        }
        assert!(
            check(
                &db,
                &limits(2, 100),
                &BudgetsConfig::default(),
                NOW_HOUR_SECS
            )
            .is_err()
        );
        assert!(
            check(
                &db,
                &limits(3, 100),
                &BudgetsConfig::default(),
                NOW_HOUR_SECS
            )
            .is_ok()
        );
    }

    #[test]
    fn hourly_count_includes_ended_sessions_and_resets_with_the_window() {
        let db = Arc::new(Database::open_memory().unwrap());
        add_session(&db, "a");
        add_session(&db, "b");
        db.with_conn(|c| registry::set_status_exited_if_running(c, "a").map(|_| ()))
            .unwrap();
        db.with_conn(|c| registry::set_status_exited_if_running(c, "b").map(|_| ()))
            .unwrap();
        let err = check(
            &db,
            &limits(10, 2),
            &BudgetsConfig::default(),
            NOW_HOUR_SECS,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("max_spawns_per_hour"), "{err}");
        // Two hours later the same rows are outside the window.
        db.with_conn(|c| {
            c.execute(
                "UPDATE harness_sessions SET created_at = datetime('now', '-2 hours')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        check(
            &db,
            &limits(10, 2),
            &BudgetsConfig::default(),
            NOW_HOUR_SECS,
        )
        .unwrap();
    }

    #[test]
    fn team_members_do_not_count_against_the_outside_cap() {
        let db = Arc::new(Database::open_memory().unwrap());
        add_session(&db, "root");
        add_session(&db, "kid");
        db.with_conn(|c| {
            c.execute(
                "UPDATE harness_sessions SET parent_session_id = 'root' WHERE id = 'kid'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        check(
            &db,
            &limits(2, 100),
            &BudgetsConfig::default(),
            NOW_HOUR_SECS,
        )
        .unwrap();
    }

    #[test]
    fn two_simultaneous_starts_at_the_boundary_let_exactly_one_pass() {
        let db = Arc::new(Database::open_memory().unwrap());
        let gate = Arc::new(std::sync::Barrier::new(2));
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let (db, gate) = (db.clone(), gate.clone());
                std::thread::spawn(move || {
                    gate.wait();
                    reserve_plain(
                        &db,
                        &limits(1, 100),
                        &BudgetsConfig::default(),
                        TEST_HARNESS,
                        NOW_HOUR_SECS,
                    )
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    }

    fn lane_limits(lane: &str, cap: u32) -> SpawnLimitsConfig {
        let mut l = limits(100, 1000);
        l.max_live_per_harness.insert(lane.to_string(), cap);
        l
    }

    #[test]
    fn a_full_lane_refuses_while_other_lanes_still_start() {
        let db = Arc::new(Database::open_memory().unwrap());
        let (l, b) = (lane_limits("lane-a-test", 1), BudgetsConfig::default());
        let held = reserve_plain(&db, &l, &b, "lane-a-test", NOW_HOUR_SECS).unwrap();
        let err = reserve_plain(&db, &l, &b, "lane-a-test", NOW_HOUR_SECS).unwrap_err();
        assert!(
            err.to_string().contains("lane lane-a-test is full"),
            "{err}"
        );
        let other = reserve_plain(&db, &l, &b, "lane-b-test", NOW_HOUR_SECS).unwrap();
        drop((held, other));
        reserve_plain(&db, &l, &b, "lane-a-test", NOW_HOUR_SECS).unwrap();
    }

    #[test]
    fn a_lane_with_no_cap_only_counts_toward_the_global_limit() {
        let db = Arc::new(Database::open_memory().unwrap());
        let (l, b) = (limits(100, 1000), BudgetsConfig::default());
        let held: Vec<_> = (0..3)
            .map(|_| reserve_plain(&db, &l, &b, "lane-c-test", NOW_HOUR_SECS).unwrap())
            .collect();
        assert_eq!(held.len(), 3);
    }

    #[test]
    fn a_dropped_reservation_frees_its_slot() {
        let db = Arc::new(Database::open_memory().unwrap());
        let (l, b) = (limits(1, 100), BudgetsConfig::default());
        let held = reserve_plain(&db, &l, &b, TEST_HARNESS, NOW_HOUR_SECS).unwrap();
        assert!(reserve_plain(&db, &l, &b, TEST_HARNESS, NOW_HOUR_SECS).is_err());
        drop(held);
        reserve_plain(&db, &l, &b, TEST_HARNESS, NOW_HOUR_SECS).unwrap();
    }

    const HARNESS_HARD: &str = "budgets:\n  - {name: coders, scope: 'origin:harness', period: day, limit_usd: 5, action: block}\n";
    const HARNESS_SOFT: &str = "budgets:\n  - {name: coders, scope: 'origin:harness', period: day, limit_usd: 5, action: notify}\n";

    #[test]
    fn a_used_up_hard_harness_budget_refuses_and_names_it() {
        let db = Arc::new(Database::open_memory().unwrap());
        spend(&db, "harness", 6.0, NOW_HOUR_SECS);
        let err = check(&db, &limits(10, 100), &budgets(HARNESS_HARD), NOW_HOUR_SECS)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("'coders'") && err.contains("resets at"),
            "{err}"
        );
    }

    #[test]
    fn soft_or_unexhausted_budgets_do_not_refuse() {
        let db = Arc::new(Database::open_memory().unwrap());
        spend(&db, "harness", 6.0, NOW_HOUR_SECS);
        check(&db, &limits(10, 100), &budgets(HARNESS_SOFT), NOW_HOUR_SECS).unwrap();
        let fresh = Arc::new(Database::open_memory().unwrap());
        spend(&fresh, "harness", 1.0, NOW_HOUR_SECS);
        check(
            &fresh,
            &limits(10, 100),
            &budgets(HARNESS_HARD),
            NOW_HOUR_SECS,
        )
        .unwrap();
    }

    #[test]
    fn a_global_budget_counts_harness_spend_only_when_asked() {
        let db = Arc::new(Database::open_memory().unwrap());
        spend(&db, "harness", 6.0, NOW_HOUR_SECS);
        let global = budgets(
            "budgets:\n  - {name: all, scope: global, period: day, limit_usd: 5, action: block}\n",
        );
        check(&db, &limits(10, 100), &global, NOW_HOUR_SECS).unwrap();
        let mut on = limits(10, 100);
        on.count_harness_in_global = true;
        assert!(check(&db, &on, &global, NOW_HOUR_SECS).is_err());
    }

    #[test]
    fn repeated_refusals_file_one_inbox_item_per_limit_and_period() {
        let db = Arc::new(Database::open_memory().unwrap());
        add_session(&db, "a");
        for _ in 0..3 {
            assert!(
                check(
                    &db,
                    &limits(1, 100),
                    &BudgetsConfig::default(),
                    NOW_HOUR_SECS
                )
                .is_err()
            );
        }
        assert_eq!(inbox_count(&db), 1);
        // A different limit is its own item.
        db.with_conn(|c| registry::set_status_exited_if_running(c, "a").map(|_| ()))
            .unwrap();
        assert!(check(&db, &limits(5, 1), &BudgetsConfig::default(), NOW_HOUR_SECS).is_err());
        assert_eq!(inbox_count(&db), 2);
    }

    fn card_id(db: &Database, kind: &str) -> String {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT id FROM value_items WHERE dedup_key = ?1 ORDER BY rowid DESC LIMIT 1",
                [format!("{APPROVAL_PREFIX}{kind}")],
                |r| r.get(0),
            )?)
        })
        .unwrap()
    }

    #[test]
    fn a_refused_start_files_one_card_and_the_owners_yes_lets_exactly_one_through() {
        let db = Arc::new(Database::open_memory().unwrap());
        add_session(&db, "busy");
        let (l, b) = (limits(1, 100), BudgetsConfig::default());
        let err = reserve(&db, &l, &b, TEST_HARNESS, NOW_HOUR_SECS).unwrap_err();
        let text = err.to_string();
        assert!(
            text.contains("already active") && text.contains("call harness_session_spawn again"),
            "{text}"
        );
        // A retry while the card waits files nothing new.
        reserve(&db, &l, &b, TEST_HARNESS, NOW_HOUR_SECS).unwrap_err();
        let waiting = hq_db::value_items::count_waiting_with_prefix(&db, APPROVAL_PREFIX).unwrap();
        assert_eq!(waiting, 1);
        let id = card_id(&db, "live");
        assert!(hq_db::value_items::approve_by_id(&db, &id).unwrap());
        // One yes, one start.
        let held = reserve(&db, &l, &b, TEST_HARNESS, NOW_HOUR_SECS).unwrap();
        assert!(reserve(&db, &l, &b, TEST_HARNESS, NOW_HOUR_SECS).is_err());
        drop(held);
    }

    /// A start a chat asked for is parked with its card, so the owner's yes resumes that chat and the
    /// start is made again; a start with no chat behind it only files the card.
    #[test]
    fn a_refused_start_from_a_chat_is_parked_with_its_card() {
        let call = |scope: &str| {
            serde_json::json!({
                "harness": "claude-code",
                "prompt": "fix it",
                crate::harness_session::job_card::SCOPE_ARG: scope,
            })
        };
        for (scope, parked) in [("web:t1", 1), ("web:new", 0), ("relay:telegram:42", 0)] {
            let db = Arc::new(Database::open_memory().unwrap());
            add_session(&db, "busy");
            let (l, b) = (limits(1, 100), BudgetsConfig::default());
            let err = reserve_for(&db, &l, &b, TEST_HARNESS, NOW_HOUR_SECS, Some(&call(scope)))
                .unwrap_err()
                .to_string();
            let rows = hq_db::parked_calls::list_parked(&db).unwrap();
            assert_eq!(rows.len(), parked, "{scope}");
            assert_eq!(err.contains("The start is parked"), parked == 1, "{err}");
            if let Some(row) = rows.first() {
                assert_eq!(row.tool, "harness_session_spawn");
                assert_eq!(row.dedup_key, format!("{APPROVAL_PREFIX}live"));
                assert!(!row.args_json.contains("_hq_"), "{}", row.args_json);
                assert!(row.args_json.contains("fix it"));
            }
        }
    }

    #[test]
    fn a_declined_card_says_so_and_does_not_ask_again_at_once() {
        let db = Arc::new(Database::open_memory().unwrap());
        add_session(&db, "busy");
        let (l, b) = (limits(1, 100), BudgetsConfig::default());
        reserve(&db, &l, &b, TEST_HARNESS, NOW_HOUR_SECS).unwrap_err();
        let id = card_id(&db, "live");
        hq_db::value_items::answer_by_id(&db, &id, "dismissed").unwrap();
        let text = reserve(&db, &l, &b, TEST_HARNESS, NOW_HOUR_SECS)
            .unwrap_err()
            .to_string();
        assert!(text.contains("said no"), "{text}");
        assert_eq!(
            hq_db::value_items::count_waiting_with_prefix(&db, APPROVAL_PREFIX).unwrap(),
            0
        );
    }

    #[test]
    fn a_lane_a_rate_and_a_budget_each_have_their_own_card() {
        let db = Arc::new(Database::open_memory().unwrap());
        add_session(&db, "busy");
        reserve(
            &db,
            &limits(1, 100),
            &BudgetsConfig::default(),
            TEST_HARNESS,
            NOW_HOUR_SECS,
        )
        .unwrap_err();
        reserve(
            &db,
            &lane_limits(TEST_HARNESS, 1),
            &BudgetsConfig::default(),
            TEST_HARNESS,
            NOW_HOUR_SECS,
        )
        .unwrap_err();
        let kinds: Vec<String> = db
            .with_conn(|c| {
                let mut st = c.prepare(
                    "SELECT dedup_key FROM value_items WHERE dedup_key LIKE 'spawn-limit-ok:%' ORDER BY dedup_key",
                )?;
                Ok(st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)
            })
            .unwrap();
        assert_eq!(kinds.len(), 2, "{kinds:?}");
        assert!(kinds.iter().any(|k| k.ends_with(":live")));
        assert!(kinds.iter().any(|k| k.contains(":lane:")));
    }

    #[test]
    fn both_names_of_a_lane_count_toward_its_live_cap() {
        let db = Arc::new(Database::open_memory().unwrap());
        add_session_as(&db, "a", "agy");
        add_session_as(&db, "b", "antigravity");
        for (capped, asked) in [("agy", "antigravity"), ("antigravity", "agy")] {
            let mut l = limits(10, 100);
            l.max_live_per_harness.insert(capped.into(), 2);
            let refused = lane_refusal(&db, &l, asked, 0, 0).unwrap();
            assert!(refused.is_some_and(|r| r.message.contains("2 sessions active")));
        }
    }
}
