//! The one report: bugs grouped by how far they were confirmed, then what was and was not covered.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use chrono::DateTime;
use hq_core::types::{APP_TEST_SOURCE, ValueItem, ValueKind};
use hq_db::Database;
use hq_db::app_tests::{self as store, Bug, Check, Test};
use hq_db::provenance::SourceKind;
use rusqlite::Connection;

use super::SEVERITIES;
use crate::provenance::{Recorder, Writer};

const FOLDER: &str = "Notebooks/Projects/App tests";

/// How far a bug was confirmed, in the order the report lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    Repeated,
    Sometimes,
    OwnOnly,
    Untried,
    NotRepeated,
}

impl Standing {
    const ALL: [Standing; 5] = [
        Standing::Repeated,
        Standing::Sometimes,
        Standing::OwnOnly,
        Standing::Untried,
        Standing::NotRepeated,
    ];

    fn heading(self) -> &'static str {
        match self {
            Standing::Repeated => "Repeated by a second tester",
            Standing::Sometimes => "Happens only sometimes",
            Standing::OwnOnly => "Repeated only by the tester who found it",
            Standing::Untried => "Not tried a second time",
            Standing::NotRepeated => "Could not be repeated",
        }
    }
}

fn standing(bug: &Bug, checks: &[&Check]) -> Standing {
    let says = |result: &str, own: bool| {
        checks
            .iter()
            .any(|k| k.result == result && (k.tester == bug.reporter) == own)
    };
    match (
        says(store::REPEATED, false),
        says(store::NOT_REPEATED, false),
    ) {
        (true, false) => Standing::Repeated,
        (true, true) => Standing::Sometimes,
        (false, true) => Standing::NotRepeated,
        (false, false) if says(store::REPEATED, true) => Standing::OwnOnly,
        (false, false) if says(store::NOT_REPEATED, true) => Standing::NotRepeated,
        (false, false) => Standing::Untried,
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Counts {
    pub repeated: usize,
    pub seen_once: usize,
    pub not_repeated: usize,
    pub covered: usize,
    pub areas: usize,
}

impl Counts {
    pub fn summary(&self) -> String {
        format!(
            "{} repeated by a second tester, {} not confirmed, {} could not be repeated. {} of {} areas covered.",
            self.repeated, self.seen_once, self.not_repeated, self.covered, self.areas
        )
    }
}

pub(super) fn write(c: &Connection, test: &Test) -> Result<(String, Counts)> {
    let areas = store::areas(c, &test.id)?;
    let checks = store::checks(c, &test.id)?;
    let testers = store::testers(c, &test.id)?;
    let mut bugs: Vec<Bug> = store::bugs(c, &test.id)?
        .into_iter()
        .filter(|b| b.same_as.is_none())
        .collect();
    bugs.sort_by_key(|b| (SEVERITIES.iter().position(|s| *s == b.severity), b.n));
    // Testers by number: two helpers of one kind have the same name.
    let who = |id: &str| {
        testers
            .iter()
            .position(|t| t.tester == id)
            .map_or_else(|| "a tester".to_string(), |i| format!("tester {}", i + 1))
    };

    let mut counts = Counts {
        covered: areas.iter().filter(|a| a.state == store::DONE).count(),
        areas: areas.len(),
        ..Counts::default()
    };
    let mut sections = String::new();
    for group in Standing::ALL {
        let mut body = String::new();
        for bug in &bugs {
            // A second tester's find folds the checks of every filing into the one kept.
            let of_bug: Vec<&Check> = checks
                .iter()
                .filter(|k| k.bug_n == bug.n && k.result != store::CHECK_TAKEN)
                .collect();
            if standing(bug, &of_bug) != group {
                continue;
            }
            match group {
                Standing::Repeated => counts.repeated += 1,
                Standing::NotRepeated => counts.not_repeated += 1,
                _ => counts.seen_once += 1,
            }
            let _ = write!(
                body,
                "\n### {}. {} ({})\n\nWhere: {}\n\n",
                bug.n, bug.title, bug.severity, bug.place
            );
            for (i, step) in bug.steps.lines().enumerate() {
                let _ = writeln!(body, "{}. {step}", i + 1);
            }
            let _ = write!(
                body,
                "\nExpected: {}\n\nHappened: {}\n\nFound by {}.",
                bug.expected,
                bug.actual,
                who(&bug.reporter)
            );
            for check in of_bug {
                let word = match check.result.as_str() {
                    store::REPEATED => "Repeated",
                    store::NOT_REPEATED => "Not repeated",
                    _ => "Unclear",
                };
                let _ = write!(body, " {word} by {}", who(&check.tester));
                if !check.note.is_empty() {
                    let _ = write!(body, " ({})", check.note);
                }
                body.push('.');
            }
            body.push('\n');
        }
        if !body.is_empty() {
            let _ = write!(sections, "\n## {}\n{body}", group.heading());
        }
    }

    let mut out = format!(
        "# App test: {}\n\nApp: {}\n\n{}\n\nThe words below are what testers saw. HQ did not check them itself.\n",
        test.title,
        test.target,
        counts.summary()
    );
    if bugs.is_empty() {
        out.push_str("\nNo bugs were filed.\n");
    }
    out.push_str(&sections);
    out.push_str("\n## Areas\n\n");
    for area in &areas {
        let how = match area.state.as_str() {
            store::DONE => format!("covered by {}. {}", who(&area.tester), area.note),
            store::BLOCKED => format!("blocked for {}. {}", who(&area.tester), area.note),
            store::TAKEN => format!("started by {}, never finished", who(&area.tester)),
            _ => "not tested".to_string(),
        };
        let _ = writeln!(out, "- {}: {how}", area.name);
    }
    if !testers.is_empty() {
        out.push_str("\n## Testers\n\n");
        for (i, t) in testers.iter().enumerate() {
            let _ = writeln!(out, "- tester {}: {}", i + 1, t.label);
        }
    }
    Ok((out, counts))
}

/// Saves the report of a test just closed and raises one item. A test nobody worked on says nothing.
pub(super) fn publish(db: &Arc<Database>, vault: &Path, test: &Test, now: i64) -> Result<()> {
    let (text, counts) = db.with_conn(|c| write(c, test))?;
    if db.with_conn(|c| store::testers(c, &test.id))?.is_empty() {
        return Ok(());
    }
    let date = DateTime::from_timestamp(now, 0).unwrap_or_default();
    let (_, day) = hq_db::owner_prefs::wall_clock(db, date);
    let name: String = test
        .title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(60)
        .collect();
    let rel = format!("{FOLDER}/{day} {name} {}.md", test.id);
    let path = vault.join(&rel);
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let note = format!("---\ntags:\n  - app-test\n---\n\n{text}");
    hq_core::fs_atomic::write_atomic(&path, note.as_bytes())?;
    // Written from what testers saw, so it is an agent's note and never counts as the owner's words.
    Recorder::new(db.clone(), vault.to_path_buf()).record(
        &rel,
        &Writer {
            actor_id: Some("hq:app-test".into()),
            source_kind: SourceKind::Agent,
            session_id: None,
            task_id: None,
        },
    );
    db.with_conn(|c| store::set_report_path(c, &test.id, &rel))?;
    let title = match counts.repeated {
        1 => format!("App test of {}: 1 bug confirmed", test.title),
        n => format!("App test of {}: {n} bugs confirmed", test.title),
    };
    let item = ValueItem::new(APP_TEST_SOURCE, ValueKind::Fyi, title, counts.summary())
        .with_dedup_key(format!("app-test:{}", test.id))
        .with_file(rel);
    hq_db::value_items::emit(db, &item)?;
    Ok(())
}
