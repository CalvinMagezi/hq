//! The runner against scripted computers and an in-memory database.

use super::*;
use anyhow::bail;
use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use hq_db::harness_sessions_registry::settle::{
    DoneReport, store_done_report, store_review_verdict,
};
use hq_db::harness_sessions_registry::{self as registry, NewSession, Placement};
use hq_db::tasks as t;
use hq_db::value_items;
use std::sync::{Arc, Mutex};

use crate::harness_session::choose::Lane;

fn lane(name: &str, left: Option<u8>) -> Lane {
    Lane {
        name: name.to_string(),
        running: 0,
        unusable: None,
        pressure: None,
        unreliable: None,
        silent: false,
        verified: left.is_some(),
        remaining_pct: left,
        expiring_pct: None,
        stack_affinity: 0,
        review_score: 0,
        reserved: None,
        metered: false,
    }
}

#[derive(Default)]
struct Script {
    /// Computers and their lanes; a computer that is off has none.
    computers: Vec<(String, Option<Vec<Lane>>)>,
    started: Vec<Value>,
    stopped: Vec<String>,
    refuse_starts: bool,
}

struct Scripted {
    db: Arc<Database>,
    script: Mutex<Script>,
}

#[async_trait]
impl Fleet for Scripted {
    async fn computers(&self) -> Vec<String> {
        let script = self.script.lock().unwrap();
        script.computers.iter().map(|(n, _)| n.clone()).collect()
    }

    async fn lanes(&self, computer: &str) -> Result<Vec<Lane>> {
        let script = self.script.lock().unwrap();
        match script.computers.iter().find(|(n, _)| n == computer) {
            Some((_, Some(lanes))) => Ok(lanes.clone()),
            _ => bail!("unreachable"),
        }
    }

    async fn start(&self, args: Value) -> Result<String> {
        let mut script = self.script.lock().unwrap();
        if script.refuse_starts {
            bail!("every helper slot is taken");
        }
        script.started.push(args.clone());
        let id = format!("s{}", script.started.len());
        let (host, harness) = (
            args["host"].as_str().unwrap().to_string(),
            args["harness"].as_str().unwrap().to_string(),
        );
        self.db.with_conn(|c| {
            registry::insert(
                c,
                &NewSession {
                    id: &id,
                    harness: &harness,
                    label: "night test",
                    cwd: "/t",
                    mission_id: None,
                    placement: Placement {
                        host: &host,
                        agent_name: &id,
                        workspace_id: "w",
                        pane_id: "p",
                    },
                    purpose: Some("review"),
                },
            )
        })?;
        Ok(id)
    }

    async fn stop(&self, session_id: &str) -> Result<()> {
        let mut script = self.script.lock().unwrap();
        let row = self.db.with_conn(|c| registry::get(c, session_id))?;
        let off = row.is_some_and(|r| {
            script
                .computers
                .iter()
                .any(|(n, lanes)| *n == r.host && lanes.is_none())
        });
        if off {
            bail!("unreachable");
        }
        script.stopped.push(session_id.to_string());
        self.db
            .with_conn(|c| registry::set_status(c, session_id, registry::STATUS_STOPPED))
    }
}

struct Night {
    db: Arc<Database>,
    fleet: Scripted,
    cfg: NightTestsConfig,
}

impl Night {
    fn new(computers: &[(&str, Vec<Lane>)]) -> Self {
        let db = Arc::new(Database::open_memory().unwrap());
        hq_db::owner_prefs::set(&db, hq_db::owner_prefs::OWNER_TIMEZONE, "UTC").unwrap();
        let script = Script {
            computers: computers
                .iter()
                .map(|(n, l)| (n.to_string(), Some(l.clone())))
                .collect(),
            ..Script::default()
        };
        let fleet = Scripted {
            db: db.clone(),
            script: Mutex::new(script),
        };
        let cfg = NightTestsConfig {
            repos: vec!["owner/app".to_string(), "owner/lib".to_string()],
            ..NightTestsConfig::default()
        };
        Self { db, fleet, cfg }
    }

    async fn look(&self, at: DateTime<Utc>) {
        pass_with(&self.db, &self.cfg, &self.fleet, at)
            .await
            .unwrap();
    }

    fn started(&self) -> Vec<(String, String, String)> {
        let script = self.fleet.script.lock().unwrap();
        script
            .started
            .iter()
            .map(|a| {
                (
                    a["label"].as_str().unwrap().to_string(),
                    a["host"].as_str().unwrap().to_string(),
                    a["harness"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    }

    fn stopped(&self) -> Vec<String> {
        self.fleet.script.lock().unwrap().stopped.clone()
    }

    fn power(&self, computer: &str, lanes: Option<Vec<Lane>>) {
        let mut script = self.fleet.script.lock().unwrap();
        for c in &mut script.computers {
            if c.0 == computer {
                c.1 = lanes.clone();
            }
        }
    }

    fn file_verdict(&self, session: &str, kind: Kind, failing: &[(&str, &str)]) {
        let criteria: Vec<Value> = kind
            .criteria()
            .iter()
            .map(|(slug, text)| {
                let note = failing.iter().find(|(s, _)| s == slug).map(|(_, n)| *n);
                json!({
                    "text": text,
                    "result": if note.is_some() { "fail" } else { "pass" },
                    "note": note.unwrap_or_default(),
                })
            })
            .collect();
        let verdict = json!({ "criteria": criteria }).to_string();
        self.db
            .with_conn(|c| store_review_verdict(c, session, &verdict))
            .unwrap();
    }

    fn runs(&self, night: &str) -> Vec<store::Run> {
        store::of_night(&self.db, night).unwrap()
    }

    fn tasks(&self) -> Vec<t::Task> {
        self.db
            .with_conn(|c| t::list_tasks(c, &t::TaskFilter::default()))
            .unwrap()
    }

    fn notices(&self) -> Vec<(String, String)> {
        value_items::list_by_state(&self.db, hq_core::types::ValueState::Pending)
            .unwrap()
            .into_iter()
            .map(|i| (i.title, i.body))
            .collect()
    }
}

/// `hour`:`minute` UTC, `day` of January 2026.
fn at(day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 1, day, hour, minute, 0).unwrap()
}

fn two_computers() -> Night {
    Night::new(&[
        (
            "air",
            vec![lane("codex", Some(90)), lane("gemini", Some(80))],
        ),
        (
            "pro",
            vec![lane("codex", Some(90)), lane("gemini", Some(80))],
        ),
    ])
}

#[tokio::test]
async fn nothing_starts_until_projects_are_listed_and_only_in_the_window() {
    let mut night = two_computers();
    let listed = std::mem::take(&mut night.cfg.repos);
    night.look(at(2, 1, 0)).await;
    assert!(night.started().is_empty());
    night.cfg.repos = listed;
    night.look(at(2, 0, 50)).await;
    night.look(at(2, 6, 0)).await;
    assert!(night.started().is_empty());
    assert!(night.notices().is_empty());

    night.look(at(2, 1, 0)).await;
    assert_eq!(
        night.started(),
        [
            (
                "night test app break-in".into(),
                "air".into(),
                "codex".into()
            ),
            (
                "night test lib break-in".into(),
                "pro".into(),
                "gemini".into()
            ),
        ]
    );
    // Both computers are busy, so the third run waits for one of them.
    night.look(at(2, 1, 10)).await;
    assert_eq!(night.started().len(), 2);
}

#[tokio::test]
async fn a_night_takes_its_runs_in_turn_and_stops_at_the_limit() {
    let night = two_computers();
    night.look(at(2, 1, 0)).await;
    night.file_verdict("s1", Kind::BreakIn, &[]);
    night.file_verdict("s2", Kind::BreakIn, &[]);
    night.look(at(2, 2, 0)).await;
    assert_eq!(night.started()[2].0, "night test app use");
    night.file_verdict("s3", Kind::Use, &[]);
    night.look(at(2, 3, 0)).await;
    assert_eq!(night.started().len(), 3, "runs_per_night is 3");
    assert_eq!(night.stopped(), ["s1", "s2", "s3"]);
    // The next night carries on with what has not run.
    night.look(at(3, 1, 0)).await;
    assert_eq!(night.started()[3].0, "night test lib use");
    assert_eq!(night.started()[4].0, "night test app checks");
}

#[tokio::test]
async fn faults_are_filed_once_and_again_when_one_comes_back() {
    let mut night = two_computers();
    night.cfg.repos.truncate(1);
    night.cfg.runs_per_night = 1;
    let fault = [("secrets", "The log shows the key\nRun it with --verbose")];
    night.look(at(2, 1, 0)).await;
    night.file_verdict("s1", Kind::BreakIn, &fault);
    night.look(at(2, 2, 0)).await;
    let tasks = night.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].title, "app: The log shows the key");
    assert!(tasks[0].description.contains("> Run it with --verbose"));
    assert_eq!(night.runs("2026-01-02")[0].faults, 1);

    // Use and checks have their nights, then breaking in comes round again.
    for (day, session, kind) in [(3, "s2", Kind::Use), (4, "s3", Kind::Checks)] {
        night.look(at(day, 1, 0)).await;
        night.file_verdict(session, kind, &[]);
        night.look(at(day, 2, 0)).await;
    }
    night.look(at(5, 1, 0)).await;
    night.file_verdict("s4", Kind::BreakIn, &fault);
    night.look(at(5, 2, 0)).await;
    assert_eq!(night.tasks().len(), 1);
    let id = night.tasks()[0].id.clone();
    let comments = night.db.with_conn(|c| t::list_comments(c, &id)).unwrap();
    assert!(comments[0].body.contains("failed again on 2026-01-05"));

    night
        .db
        .with_conn(|c| Ok(c.execute("UPDATE tasks SET status = 'complete' WHERE id = ?1", [&id])?))
        .unwrap();
    for (day, session, kind) in [(6, "s5", Kind::Use), (7, "s6", Kind::Checks)] {
        night.look(at(day, 1, 0)).await;
        night.file_verdict(session, kind, &[]);
        night.look(at(day, 2, 0)).await;
    }
    night.look(at(8, 1, 0)).await;
    night.file_verdict("s7", Kind::BreakIn, &fault);
    night.look(at(8, 2, 0)).await;
    assert_eq!(night.tasks().len(), 2, "a fault that came back is new work");
}

#[tokio::test]
async fn a_computer_lost_in_a_power_cut_is_replaced_and_its_helper_stopped_later() {
    let night = two_computers();
    night.look(at(2, 1, 0)).await;
    night.power("air", None);
    night.file_verdict("s2", Kind::BreakIn, &[]);
    night.look(at(2, 2, 0)).await;
    // The free computer goes on; the lost one still holds its run.
    assert_eq!(night.started()[2].1, "pro");
    night.file_verdict("s3", Kind::Use, &[]);
    night.look(at(2, 4, 5)).await;
    let runs = night.runs("2026-01-02");
    assert_eq!(runs[0].state, store::INTERRUPTED);
    // What was cut off has another try, and a lost run does not use up the night.
    assert_eq!(
        night.started()[3],
        (
            "night test app break-in".into(),
            "pro".into(),
            "gemini".into()
        )
    );
    assert!(!night.stopped().contains(&"s1".to_string()));
    night.power("air", Some(vec![lane("codex", Some(90))]));
    night.look(at(2, 4, 30)).await;
    assert!(night.stopped().contains(&"s1".to_string()));
}

#[tokio::test]
async fn the_owner_hears_once_when_the_night_is_over() {
    let night = two_computers();
    night.look(at(2, 1, 0)).await;
    night.file_verdict("s1", Kind::BreakIn, &[("files", "It reads /etc")]);
    night.file_verdict("s2", Kind::BreakIn, &[]);
    night.look(at(2, 2, 0)).await;
    night.file_verdict("s3", Kind::Use, &[]);
    night.look(at(2, 3, 0)).await;
    assert!(night.notices().is_empty(), "the window is still open");
    night.look(at(2, 6, 0)).await;
    night.look(at(2, 7, 0)).await;
    let notices = night.notices();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].0, "Night tests: 1 fault found");
    assert!(
        notices[0]
            .1
            .contains("app, break in: 1 fault (air, codex).")
    );
    assert!(
        notices[0]
            .1
            .contains("lib, break in: nothing found (pro, gemini).")
    );
}

#[tokio::test]
async fn a_night_with_no_computer_says_so() {
    let night = two_computers();
    night.power("air", None);
    night.power("pro", None);
    night.look(at(2, 1, 0)).await;
    night.look(at(2, 6, 0)).await;
    assert_eq!(
        night.notices(),
        [(
            "Night tests did not run".to_string(),
            "No computer answered.".to_string()
        )]
    );
}

#[tokio::test]
async fn only_agents_with_allowance_to_spare_and_listed_computers_are_used() {
    let mut kept = lane("claude-code", Some(99));
    kept.reserved = Some("HQ thinks on it".into());
    let mut paid = lane("hq-edge", None);
    paid.metered = true;
    let mut night = Night::new(&[
        ("air", vec![kept, paid, lane("github-copilot", Some(14))]),
        ("pro", vec![lane("codex", Some(97))]),
    ]);
    night.cfg.computers = vec!["air".to_string()];
    night.look(at(2, 1, 0)).await;
    assert!(night.started().is_empty());
    night.look(at(2, 6, 0)).await;
    assert!(night.notices()[0].1.contains("at least 40%"));
}

#[tokio::test]
async fn a_start_that_fails_is_not_repeated_on_the_same_agent() {
    let night = two_computers();
    night.fleet.script.lock().unwrap().refuse_starts = true;
    night.look(at(2, 1, 0)).await;
    let runs = night.runs("2026-01-02");
    assert_eq!(runs.len(), plan::MOST_LOST);
    let tried: std::collections::HashSet<_> = runs.iter().map(|r| (&r.host, &r.harness)).collect();
    assert_eq!(tried.len(), runs.len());
}

#[tokio::test]
async fn a_helper_with_no_verdict_is_closed() {
    let night = two_computers();
    night.look(at(2, 1, 0)).await;
    // One ends by itself, one says it is done and files nothing.
    night
        .db
        .with_conn(|c| registry::set_status(c, "s1", registry::STATUS_EXITED))
        .unwrap();
    let report = DoneReport {
        summary: "done".into(),
        artifacts: Vec::new(),
        unsure: Vec::new(),
        ..Default::default()
    };
    night
        .db
        .with_conn(|c| store_done_report(c, "s2", &report))
        .unwrap();
    night.look(at(2, 1, 30)).await;
    assert_eq!(night.runs("2026-01-02")[1].state, store::RUNNING);
    night.look(at(2, 1, 50)).await;
    let runs = night.runs("2026-01-02");
    assert_eq!(runs[0].state, store::NO_REPORT);
    assert_eq!(runs[1].state, store::NO_REPORT);
    assert!(night.stopped().contains(&"s2".to_string()));
}

#[tokio::test]
async fn a_job_that_never_reports_does_not_take_every_night() {
    let mut night = two_computers();
    night.cfg.runs_per_night = 1;
    for day in 2..=7 {
        night.look(at(day, 1, 0)).await;
        // Past the three hours a helper gets.
        night.look(at(day, 4, 30)).await;
    }
    let labels: std::collections::HashSet<_> = night.started().into_iter().map(|s| s.0).collect();
    assert_eq!(
        labels.len(),
        6,
        "two projects, three kinds, each had a turn"
    );
}

#[tokio::test]
async fn turning_it_off_stops_what_is_running() {
    let mut night = two_computers();
    night.look(at(2, 1, 0)).await;
    night.cfg.repos.clear();
    night.look(at(2, 1, 10)).await;
    assert_eq!(night.stopped(), ["s1", "s2"]);
    assert!(
        night
            .runs("2026-01-02")
            .iter()
            .all(|r| r.state == store::INTERRUPTED)
    );
}

#[test]
fn the_brief_carries_every_criterion_and_the_limits() {
    for kind in Kind::ALL {
        let brief = brief::prompt("owner/app", kind);
        for (_, text) in kind.criteria() {
            assert!(brief.contains(text), "{text}");
        }
        assert!(brief.contains("Never push, publish"));
        assert!(brief.contains("report_review"));
    }
}
