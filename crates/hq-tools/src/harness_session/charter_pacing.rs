//! The allowance policy of the chat's charter, as the router reads it (`docs/security/CHARTERS.md`,
//! "Allowance"). A start made for a chat with a charter in force is routed with that charter's
//! reserve and pace; any other start is routed exactly as before. Reading only: this module never
//! changes a charter, and a store that cannot be read means no pacing.

use super::*;
use crate::lane_gate::Pacing;
use hq_db::charters;

/// The charter's pacing as the router carries it: whole percent, so `Work` stays comparable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paced {
    pub reserve_percent: u8,
    pub to_block: bool,
    /// The charter's metered soft line has passed: lanes paid by the call take no more of its
    /// work, which moves back to the plan lanes (or waits for one).
    pub metered_stop: bool,
}

impl Paced {
    pub fn pacing(self) -> Pacing {
        Pacing {
            reserve_percent: f64::from(self.reserve_percent),
            to_block: self.to_block,
        }
    }
}

/// The chat a start belongs to: the scope the approval layer set on the call, else the chat of the
/// job card the start runs under.
fn scope_for(db: &Database, args: &Value) -> Option<String> {
    job_card::scope_of(args).or_else(|| job_card::current_card(db).map(|c| c.scope))
}

/// The pacing of the charter in force for this start's chat, and that charter's id. A start under
/// an active job card and no charter (a night's queue) is paced with the default owner reserve
/// and has no charter id: weekly and monthly windows keep their share for the owner's morning
/// (`DEFAULT_OWNER_RESERVE_PERCENT`), a pressed lane still takes work after lanes that are not,
/// and a start that finds no lane keeps its old behaviour (an error, not a charter wait).
pub(super) fn for_call(db: &Database, args: &Value) -> Option<(Paced, Option<String>)> {
    let scope = scope_for(db, args)?;
    let now = chrono::Utc::now().timestamp();
    if let Some(row) = charters::active_for_scope(db, &scope, now).ok().flatten() {
        return Some((
            Paced {
                reserve_percent: row.reserve_percent.round().clamp(0.0, 50.0) as u8,
                to_block: row.pace_to == "block",
                metered_stop: metered_line_passed(db, &row),
            },
            Some(row.id),
        ));
    }
    hq_db::job_cards::active_for_scope(db, &scope, now)
        .ok()
        .flatten()?;
    Some((
        Paced {
            reserve_percent: hq_core::charter::DEFAULT_OWNER_RESERVE_PERCENT as u8,
            to_block: false,
            metered_stop: false,
        },
        None,
    ))
}

/// Whether the charter's metered soft line (`metered_soft_usd`) has been passed by what the lanes
/// paid by the call have spent since the charter began. No line set, or a ledger that cannot be
/// read, means no stop: the line only ever moves work off a paid lane, never onto one.
fn metered_line_passed(db: &Database, row: &charters::Row) -> bool {
    let Some(line) = row.metered_soft_cents else {
        return false;
    };
    let cfg = super::brain_guard::current_config().agent_host;
    let metered: Vec<String> = cfg
        .harness_profiles
        .keys()
        .filter(|name| super::metered::is_metered(&cfg, name))
        .cloned()
        .collect();
    charters::lane_spend_cents(db, row.created_at, &metered).is_ok_and(|spent| spent >= line)
}

/// Why the charter has no room for one more helper, when it has none: the live helpers (of every
/// kind) already number what the charter said may run at once (`helpers_at_once`). Said as a wait
/// (`admit::WAIT_WORDS`), so a start that must wait is queued and woken, never refused outright.
pub(super) fn helpers_full(db: &Database, charter: &str) -> Option<anyhow::Error> {
    let row = charters::get(db, charter).ok().flatten()?;
    let live = super::admit::running_now(db)?;
    (live >= row.helpers_at_once).then(|| {
        anyhow::anyhow!(
            "{}: {live} helpers are running and the charter allows {} at once (helpers_at_once). Nothing was started; it can start as soon as one finishes.",
            super::admit::WAIT_WORDS,
            row.helpers_at_once
        )
    })
}

/// How long from now `at` is, in words the owner reads.
fn in_words(now: i64, at: i64) -> String {
    let mins = ((at - now).max(60) + 59) / 60;
    if mins >= 120 {
        format!("in about {} hours", (mins + 30) / 60)
    } else {
        format!("in about {mins} minute{}", if mins == 1 { "" } else { "s" })
    }
}

/// A start that found no lane with room, made inside a charter: the wait is kept on the charter
/// (`next_wake_at`, the earliest reset HQ can read) so the pulse wakes the chat then
/// (`hq_core::pulse::CharterFacts`), and the model is told to say so once and stop instead of
/// asking the owner or trying another way. Returns the error the model reads. The first time for
/// this wake it also says the owner has not been told yet.
pub(super) fn queued(
    db: &Database,
    cfg: &hq_core::config::HqConfig,
    (host, purpose): (&str, Purpose),
    charter: &str,
    err: anyhow::Error,
) -> anyhow::Error {
    let now = chrono::Utc::now().timestamp();
    let opening = choose::next_opening(db, cfg, host, purpose);
    // With no reset to read the time is HQ's own guess, so a retry already set is kept: a new one
    // each call would tell the owner again for the same wait.
    let wake = match &opening {
        Some((at, _)) => *at,
        None => hq_db::charters::get(db, charter)
            .ok()
            .flatten()
            .and_then(|row| row.next_wake_at)
            .filter(|at| *at > now)
            .unwrap_or(now + hq_db::refill_waits::gap_secs(0)),
    };
    let when = in_words(now, wake);
    let line = match &opening {
        Some((_, lane)) => format!(
            "No agent can take the next start right now. HQ keeps it queued and starts it again by itself when a lane opens: the earliest is {lane}, {when}."
        ),
        None => "No agent can take the next start right now. HQ keeps it queued and starts it again by itself as soon as a lane is free.".to_string(),
    };
    let first = hq_db::charters::note_wait(db, charter, wake, &line).unwrap_or(false);
    let say = if first {
        "Say it to the owner once, in one line"
    } else {
        "The owner was already told; add nothing"
    };
    anyhow::anyhow!(
        "{err} A charter is in force for this chat, so HQ queued this start: it wakes this chat to start it again {when}. Do not ask the owner, do not start it another way and do not retry now. {say}, and end your turn."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::charter::{Charter, Fields, Scope};

    fn charter(db: &Database) -> String {
        let c = Charter::from_fields(Fields {
            goal: "Ship the app change",
            scope: Scope {
                folders: vec!["/work/app".into()],
                ..Scope::default()
            },
            ..Fields::default()
        })
        .unwrap();
        hq_db::charters::create(db, "web:t1", &c, chrono::Utc::now().timestamp())
            .unwrap()
            .id
    }

    #[test]
    fn a_start_with_no_lane_inside_a_charter_is_queued_with_a_wake_and_said_once() {
        let db = Database::open_memory().unwrap();
        let id = charter(&db);
        let cfg = hq_core::config::HqConfig::default();
        let first = queued(
            &db,
            &cfg,
            ("local", Purpose::Code),
            &id,
            anyhow::anyhow!("no agent can take code work right now: codex is at its limit."),
        );
        let said = format!("{first:#}");
        // Still a lane wait, so the pipeline and the refill logic keep reading it as one.
        assert!(
            crate::harness_session::choose::is_lane_wait(&said),
            "{said}"
        );
        assert!(said.contains("charter") && said.contains("Say it to the owner once"));
        let row = hq_db::charters::get(&db, &id).unwrap().unwrap();
        let wake = row.next_wake_at.expect("the wake is kept on the charter");
        assert!(wake > chrono::Utc::now().timestamp());
        assert!(
            row.wait_line
                .is_some_and(|l| l.contains("No agent can take"))
        );
        // The same wake again: the owner is not told twice.
        let again = queued(
            &db,
            &cfg,
            ("local", Purpose::Code),
            &id,
            anyhow::anyhow!("no agent can take code work right now"),
        );
        assert!(format!("{again:#}").contains("already told"));

        // With no reset to read, a later start keeps the retry already set: a second on the
        // clock does not make it a new wait.
        hq_db::charters::note_wait(&db, &id, wake - 5, "waiting").unwrap();
        let later = queued(
            &db,
            &cfg,
            ("local", Purpose::Code),
            &id,
            anyhow::anyhow!("no agent can take code work right now"),
        );
        assert!(format!("{later:#}").contains("already told"));
    }

    fn args_for(scope: &str) -> Value {
        json!({ job_card::SCOPE_ARG: scope })
    }

    #[test]
    fn a_night_under_a_job_card_and_no_charter_keeps_the_default_reserve_and_no_charter_wait() {
        let db = Database::open_memory().unwrap();
        let now = chrono::Utc::now().timestamp();
        // No card, no charter: routed as before.
        assert!(for_call(&db, &args_for("web:t1")).is_none());
        hq_db::job_cards::create(
            &db,
            "web:t1",
            ("/work/app", "local", "acme/app", "hq/night"),
            (8 * 3600, 3),
            now,
        )
        .unwrap();
        let (paced, charter) = for_call(&db, &args_for("web:t1")).expect("a card paces the night");
        assert_eq!(paced.reserve_percent, 15);
        assert!(!paced.to_block);
        assert_eq!(
            charter, None,
            "no charter: a start with no lane is not queued as one"
        );
        // Another chat's start is untouched.
        assert!(for_call(&db, &args_for("web:other")).is_none());
        // A charter for the chat wins and carries its own id.
        let id = charter_for(&db, "web:t1");
        assert_eq!(for_call(&db, &args_for("web:t1")).unwrap().1, Some(id));
    }

    fn charter_for(db: &Database, scope: &str) -> String {
        let c = Charter::from_fields(Fields {
            goal: "Ship it",
            scope: Scope {
                folders: vec!["/work/app".into()],
                ..Scope::default()
            },
            ..Fields::default()
        })
        .unwrap();
        hq_db::charters::create(db, scope, &c, chrono::Utc::now().timestamp())
            .unwrap()
            .id
    }

    #[test]
    fn waits_are_spoken_in_minutes_then_hours() {
        assert_eq!(in_words(0, 10), "in about 1 minute");
        assert_eq!(in_words(0, 45 * 60), "in about 45 minutes");
        assert_eq!(in_words(0, 3 * 3600), "in about 3 hours");
    }
}
