//! The weekly look back: what the Scorecard says got worse over the week, and which skills HQ's
//! owner made that nobody has loaded for a month. It adds lines to the weekly adoption digest
//! rather than raising an item of its own, so there is one weekly "how is HQ doing" message.
//!
//! Counts and names only, read from this device: the Scorecard note's own history, the skills
//! folder and the skill-load log. No model, no chat text, nothing leaves the device.

use std::path::Path;

use chrono::{DateTime, Duration, Utc};
use hq_db::Database;
use rusqlite::params;

use super::{Better, Measure, NOTE_PATH, Snapshot, Unit, history_in, skills_dir};

/// Days a skill goes unloaded before the review mentions it.
pub const IDLE_SKILL_DAYS: i64 = 28;
/// Skills and measures named in one line; the rest are in the vault.
const MAX_NAMED: usize = 5;
/// The run to compare with is at least this many days older than the newest one.
const COMPARE_DAYS: i64 = 6;

/// A move worth saying: a percentage by two points, anything else by a tenth of where it was
/// (and by at least one, so a count of 2 turning 3 is not "worse").
fn moved_worse(m: &Measure, then: &Measure) -> bool {
    let (Some(now), Some(was)) = (m.value, then.value) else {
        return false;
    };
    let delta = now - was;
    let worse = match m.better {
        Better::Up => delta < 0.0,
        Better::Down => delta > 0.0,
        Better::Neither => false,
    };
    let big = match m.unit {
        Unit::Percent => delta.abs() >= 2.0,
        Unit::Count | Unit::Minutes => delta.abs() >= 1.0 && delta.abs() >= was.abs() * 0.1,
        Unit::Ratio => delta.abs() >= 0.05 && delta.abs() >= was.abs() * 0.1,
    };
    worse && big
}

/// "Label (was, now)" for each measure that got worse between two runs.
pub fn got_worse(now: &Snapshot, then: &Snapshot) -> Vec<String> {
    now.measures
        .iter()
        .filter_map(|m| {
            let prev = then.measures.iter().find(|b| b.id == m.id)?;
            if !moved_worse(m, prev) {
                return None;
            }
            Some(format!(
                "{} ({} to {})",
                m.label.to_lowercase(),
                m.unit.show(prev.value?),
                m.unit.show(m.value?)
            ))
        })
        .collect()
}

/// Skills in the owner's skills folder that were last edited more than `days` ago and were not
/// loaded once in that time. Held proposals (`_proposed`) and hidden folders are left out.
pub fn idle_skills(db: &Database, dir: &Path, now: DateTime<Utc>, days: i64) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let cutoff = now - Duration::days(days);
    let from = cutoff.format("%Y-%m-%d %H:%M:%S").to_string();
    let mut idle = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('_') || name.starts_with('.') {
            continue;
        }
        let Ok(edited) =
            std::fs::metadata(entry.path().join("SKILL.md")).and_then(|m| m.modified())
        else {
            continue;
        };
        if DateTime::<Utc>::from(edited) > cutoff {
            continue;
        }
        let loads: i64 = db
            .with_conn(|c| {
                c.query_row(
                    "SELECT COUNT(*) FROM skill_invocations WHERE skill_name = ?1 AND loaded_at >= ?2",
                    params![name, from],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .unwrap_or(1);
        if loads == 0 {
            idle.push(name);
        }
    }
    idle.sort();
    idle
}

fn named(list: &[String]) -> String {
    let mut out = list
        .iter()
        .take(MAX_NAMED)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if list.len() > MAX_NAMED {
        out.push_str(&format!("; and {} more", list.len() - MAX_NAMED));
    }
    out
}

/// The review lines for the digest, or none when nothing moved the wrong way and no skill sits
/// idle. Each line ends in what to say next.
pub fn lines(vault_path: &Path, db: &Database, now: DateTime<Utc>) -> Vec<String> {
    let mut out = Vec::new();
    let text = std::fs::read_to_string(vault_path.join(NOTE_PATH)).unwrap_or_default();
    let history = history_in(&text);
    if let Some(latest) = history.last() {
        let then = history
            .iter()
            .rev()
            .find(|s| s.at <= latest.at - Duration::days(COMPARE_DAYS));
        if let Some(then) = then {
            let worse = got_worse(latest, then);
            if !worse.is_empty() {
                out.push(format!(
                    "Got worse since last week: {}. The Scorecard note in the vault shows each \
                     measure over time; ask me about any of them.",
                    named(&worse)
                ));
            }
        }
    }
    let idle = idle_skills(db, &skills_dir(vault_path), now, IDLE_SKILL_DAYS);
    if !idle.is_empty() {
        out.push(format!(
            "Skills nobody has loaded in {IDLE_SKILL_DAYS} days: {}. Say \"retire <name>\" and I \
             will remove one (it is kept, and \"revert <name>\" brings it back), or ignore this.",
            named(&idle)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measure(id: &str, unit: Unit, better: Better, v: Option<f64>) -> Measure {
        Measure {
            id: id.into(),
            label: format!("Label {id}"),
            unit,
            better,
            value: v,
            note: String::new(),
        }
    }

    fn snap(at: DateTime<Utc>, measures: Vec<Measure>) -> Snapshot {
        Snapshot {
            at,
            window_days: 7,
            measures,
        }
    }

    #[test]
    fn only_a_clear_move_the_wrong_way_is_called_worse() {
        let t = Utc::now();
        let before = snap(
            t - Duration::days(7),
            vec![
                measure("cache", Unit::Percent, Better::Up, Some(70.0)),
                measure("stale", Unit::Percent, Better::Down, Some(10.0)),
                measure("small", Unit::Percent, Better::Up, Some(70.0)),
                measure("count", Unit::Count, Better::Down, Some(2.0)),
                measure("churn", Unit::Count, Better::Neither, Some(1.0)),
                measure("gone", Unit::Count, Better::Up, None),
            ],
        );
        let now = snap(
            t,
            vec![
                measure("cache", Unit::Percent, Better::Up, Some(62.0)),
                measure("stale", Unit::Percent, Better::Down, Some(5.0)),
                measure("small", Unit::Percent, Better::Up, Some(69.0)),
                measure("count", Unit::Count, Better::Down, Some(3.0)),
                measure("churn", Unit::Count, Better::Neither, Some(30.0)),
                measure("gone", Unit::Count, Better::Up, Some(0.0)),
            ],
        );
        // cache fell 8 points (worse); stale improved; small moved 1 point; count moved by 1 on
        // a base of 2, which is over a tenth and over one, so it counts; churn has no direction;
        // gone had no earlier reading.
        assert_eq!(
            got_worse(&now, &before),
            vec![
                "label cache (70.0% to 62.0%)".to_string(),
                "label count (2 to 3)".to_string()
            ]
        );
    }

    #[test]
    fn a_skill_nobody_loaded_for_a_month_is_named_and_a_used_or_fresh_one_is_not() {
        let tmp = tempfile::tempdir().unwrap();
        let skills = tmp.path().join("skills");
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(40 * 86_400);
        for (name, edited) in [
            ("old-unused", old),
            ("old-used", old),
            ("fresh", std::time::SystemTime::now()),
            ("_proposed", old),
            (".hidden", old),
        ] {
            std::fs::create_dir_all(skills.join(name)).unwrap();
            let file = skills.join(name).join("SKILL.md");
            std::fs::write(&file, "# s").unwrap();
            std::fs::File::options()
                .write(true)
                .open(&file)
                .unwrap()
                .set_modified(edited)
                .unwrap();
        }
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO skill_invocations (id, skill_name, session_id, trigger, loaded_at)
                 VALUES ('i1', 'old-used', 's', 'manual', datetime('now'))",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        // Old and never loaded is named; old but loaded this week, edited today, held and hidden
        // folders are not.
        assert_eq!(
            idle_skills(&db, &skills, Utc::now(), IDLE_SKILL_DAYS),
            vec!["old-unused".to_string()]
        );
    }

    #[test]
    fn a_vault_with_no_scorecard_and_no_skills_has_nothing_to_say() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open_memory().unwrap();
        assert!(lines(tmp.path(), &db, Utc::now()).is_empty());
    }
}
