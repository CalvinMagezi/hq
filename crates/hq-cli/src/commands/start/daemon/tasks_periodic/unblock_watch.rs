//! `unblock-watch`: hourly, looks at what each blocked task says it waits on (a date, other tasks,
//! a pull request, one of the owner's computers) and, when all of it has happened, says so in a
//! comment on the task. The morning message names those tasks. It only notices: no task is moved,
//! nothing is started and no model is called. A pull request is read through a computer's own `gh`
//! login, as `pr_watch` reads it.

use anyhow::Result;
use chrono::NaiveDate;
use hq_core::unblock::{Wait, waits};
use hq_db::Database;
use hq_tools::agent_host::{Host, PrChecksAsk};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

/// Most pull requests read in one pass.
const MAX_PR_READS: usize = 40;

/// A pass still running (a laptop that is asleep can hold a host call): the next one skips.
static IN_FLIGHT: AtomicBool = AtomicBool::new(false);

/// What has to be asked of the outside world.
trait Reads {
    /// `MERGED`, `CLOSED` or `OPEN`; `None` when it could not be read.
    fn pr_state(&mut self, repo: &str, number: u64) -> Option<String>;
    /// Whether this computer answers now.
    fn answers(&mut self, computer: &str) -> bool;
}

/// The real reads, each asked once a pass.
struct Hosts {
    hosts: Vec<Host>,
    up: HashMap<String, bool>,
    prs: HashMap<(String, u64), Option<String>>,
}

impl Hosts {
    fn is_up(&mut self, name: &str) -> bool {
        if let Some(up) = self.up.get(name) {
            return *up;
        }
        let up = self
            .hosts
            .iter()
            .find(|h| h.name() == name)
            .is_some_and(|h| h.version().is_ok());
        self.up.insert(name.to_string(), up);
        up
    }
}

impl Reads for Hosts {
    fn pr_state(&mut self, repo: &str, number: u64) -> Option<String> {
        let key = (repo.to_string(), number);
        if let Some(state) = self.prs.get(&key) {
            return state.clone();
        }
        if self.prs.len() >= MAX_PR_READS {
            return None;
        }
        let ask = PrChecksAsk {
            repo: repo.to_string(),
            number,
        };
        let names: Vec<String> = self.hosts.iter().map(|h| h.name().to_string()).collect();
        let state = names.iter().find_map(|name| {
            if !self.is_up(name) {
                return None;
            }
            let host = self.hosts.iter().find(|h| h.name() == name)?;
            let c = host.pr_checks(&ask).ok()?;
            // An answer about some other pull request is no answer.
            (c.repo.eq_ignore_ascii_case(repo) && c.number == number).then_some(c.state)
        });
        self.prs.insert(key, state.clone());
        state
    }

    fn answers(&mut self, computer: &str) -> bool {
        self.is_up(computer)
    }
}

/// What happened, in words, when `wait` is over.
fn happened(
    db: &Database,
    reads: &mut dyn Reads,
    today: NaiveDate,
    wait: &Wait,
) -> Result<Option<String>> {
    Ok(match wait {
        Wait::Date(day) => (today >= *day).then(|| format!("{day} has come")),
        Wait::Task(id) => db
            .with_conn(|c| hq_db::tasks::task_finished(c, id))?
            .is_some_and(|done| done)
            .then(|| format!("{id} is finished")),
        Wait::Pr { repo, number } => match reads.pr_state(repo, *number).as_deref() {
            Some("MERGED") => Some(format!("{repo}#{number} has merged")),
            Some("CLOSED") => Some(format!("{repo}#{number} was closed without merging")),
            _ => None,
        },
        Wait::Computer(name) => reads.answers(name).then(|| format!("{name} is reachable")),
    })
}

/// Looks at every blocked task once. Returns how many were newly said to be done waiting.
fn pass(
    db: &Database,
    reads: &mut dyn Reads,
    computers: &[String],
    today: NaiveDate,
) -> Result<usize> {
    let mut noticed = 0;
    for task in db.with_conn(hq_db::tasks::blocked_waits)? {
        let on = waits(&task.waiting_on, &task.blocked_reason, computers);
        let mut done = Vec::new();
        for wait in &on {
            match happened(db, reads, today, wait)? {
                Some(what) => done.push(what),
                None => break,
            }
        }
        let what = if !on.is_empty() && done.len() == on.len() {
            done.join("; ")
        } else if on.is_empty() && task.waiting_on.trim().is_empty() && task.dependencies_done {
            "every task it depends on is finished".to_string()
        } else {
            continue;
        };
        let body = format!("What this waited on looks over: {what}. It is still marked blocked.");
        if db.with_conn(|c| hq_db::tasks::note_wait_over(c, &task.task_id, &body))? {
            noticed += 1;
        }
    }
    Ok(noticed)
}

fn look(db: &Database) -> Result<usize> {
    let hosts = hq_tools::agent_host::all_hosts().unwrap_or_else(|e| {
        tracing::debug!(error = %e, "unblock-watch: no computers to ask");
        Vec::new()
    });
    // The computers a task can name: the paired ones, not the one HQ runs on.
    let computers: Vec<String> = hosts
        .iter()
        .map(|h| h.name().to_string())
        .filter(|n| !hq_core::config::is_own_host(n))
        .collect();
    let today = hq_tools::briefs::local_clock(db, chrono::Utc::now()).0;
    let mut reads = Hosts {
        hosts,
        up: HashMap::new(),
        prs: HashMap::new(),
    };
    pass(db, &mut reads, &computers, today)
}

pub async fn run_unblock_watch(db: &Database) -> Result<()> {
    if IN_FLIGHT.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    let db = db.clone();
    // Detached on purpose: a computer that does not answer holds only this thread.
    tokio::task::spawn_blocking(move || {
        match look(&db) {
            Ok(0) => {}
            Ok(noticed) => tracing::info!(noticed, "unblock-watch: waits that look over"),
            Err(e) => tracing::warn!(error = %e, "unblock-watch: pass failed"),
        }
        IN_FLIGHT.store(false, Ordering::Release);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Said {
        merged: Vec<u64>,
        up: Vec<String>,
    }

    impl Reads for Said {
        fn pr_state(&mut self, _: &str, number: u64) -> Option<String> {
            let state = if self.merged.contains(&number) {
                "MERGED"
            } else {
                "OPEN"
            };
            Some(state.to_string())
        }

        fn answers(&mut self, computer: &str) -> bool {
            self.up.iter().any(|c| c == computer)
        }
    }

    fn blocked(db: &Database, id: &str, waiting_on: &str, reason: &str) {
        db.with_conn(|c| {
            let task = hq_db::tasks::NewTask {
                title: "x",
                created_by: "test",
                ..Default::default()
            };
            hq_db::tasks::create_task(c, id, "in-1", &task)?;
            c.execute(
                "UPDATE tasks SET status = 'blocked', blocked_since = datetime('now', '-1 hour'), \
                 waiting_on = ?2, blocked_reason = ?3 WHERE id = ?1",
                [id, waiting_on, reason],
            )?;
            Ok(())
        })
        .unwrap();
    }

    fn said(db: &Database, id: &str) -> Vec<String> {
        db.with_conn(|c| hq_db::tasks::list_comments(c, id))
            .unwrap()
            .into_iter()
            .map(|c| c.body)
            .collect()
    }

    #[test]
    fn a_wait_that_is_over_is_said_once_and_the_task_stays_blocked() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            hq_db::tasks::create_initiative(c, "in-1", "personal", None, "Work", "work", "WK")
        })
        .unwrap();
        blocked(
            &db,
            "merged",
            "owner",
            "merge https://github.com/acme/app/pull/1",
        );
        blocked(
            &db,
            "open",
            "owner",
            "merge https://github.com/acme/app/pull/2",
        );
        blocked(
            &db,
            "both",
            "mac",
            "after https://github.com/acme/app/pull/1",
        );
        blocked(&db, "date", "2027-01-05", "");
        blocked(&db, "person", "owner", "waiting for a key");
        let computers = vec!["mac".to_string()];
        let day = |d| NaiveDate::from_ymd_opt(2027, 1, d).unwrap();
        let mut reads = Said {
            merged: vec![1],
            up: Vec::new(),
        };

        // The computer is off and the date has not come.
        assert_eq!(pass(&db, &mut reads, &computers, day(4)).unwrap(), 1);
        assert_eq!(
            said(&db, "merged"),
            ["What this waited on looks over: acme/app#1 has merged. It is still marked blocked."]
        );
        assert!(said(&db, "both").is_empty(), "all of it has to happen");

        reads.up = computers.clone();
        assert_eq!(pass(&db, &mut reads, &computers, day(5)).unwrap(), 2);
        assert_eq!(pass(&db, &mut reads, &computers, day(6)).unwrap(), 0);
        assert!(said(&db, "both")[0].contains("mac is reachable; acme/app#1 has merged"));
        assert!(said(&db, "open").is_empty() && said(&db, "person").is_empty());

        let over = db
            .with_conn(|c| hq_db::tasks::waits_over(c, 3, 10))
            .unwrap();
        assert_eq!(over.len(), 3, "{over:?}");
        let status: String = db
            .with_conn(|c| {
                Ok(
                    c.query_row("SELECT group_concat(DISTINCT status) FROM tasks", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(status, "blocked", "nothing is moved");
    }

    #[test]
    fn finished_tasks_and_dependencies_end_a_wait() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            hq_db::tasks::create_initiative(c, "in-1", "personal", None, "Work", "work", "WK")
        })
        .unwrap();
        blocked(&db, "first", "", "");
        blocked(&db, "named", "WK-001", "");
        blocked(&db, "depends", "", "");
        blocked(&db, "also-a-person", "Alex", "");
        db.with_conn(|c| {
            for id in ["depends", "also-a-person"] {
                c.execute(
                    "INSERT INTO task_dependencies (task_id, depends_on_task_id) VALUES (?1, 'first')",
                    [id],
                )?;
            }
            Ok(())
        })
        .unwrap();
        let today = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        let mut reads = Said::default();
        assert_eq!(pass(&db, &mut reads, &[], today).unwrap(), 0);
        db.with_conn(|c| {
            c.execute(
                "UPDATE tasks SET status = 'complete' WHERE id = 'first'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        assert_eq!(pass(&db, &mut reads, &[], today).unwrap(), 2);
        assert!(said(&db, "named")[0].contains("WK-001 is finished"));
        assert!(said(&db, "depends")[0].contains("every task it depends on"));
        assert!(said(&db, "also-a-person").is_empty());
    }
}
