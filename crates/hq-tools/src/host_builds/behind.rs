//! A host that is older than HQ reaches Needs you, with the way to update it.
//!
//! The builds table (`hq_db::host_builds`) already says what each computer's host runs, and the
//! desktop look marks a host that refused a call for being too old (`gate_denied`, an unknown
//! method). Every ten minutes, after the hosts are asked, one Fyi item per computer is raised
//! through `value_items::emit`: it counts against the daily nudge budget, is dropped (not queued)
//! once the budget is spent, and is shown on the owner's own devices only. It names the computer
//! and the two builds, never anything a host printed, and offers `host_update`. A computer HQ keeps
//! up to date by itself (`host_update::keep`) is raised only when HQ cannot. When the host answers on a build that is no longer behind,
//! or does what it refused, the item leaves.
//!
//! HQ moves several times a day, so a build or two behind is the normal state of a host and says
//! nothing: only a refusal, a host too old to name its build, or a lag of [`BEHIND_MIN_BUILDS`] or
//! more raises anything.

use std::collections::HashSet;

use anyhow::Result;
use hq_core::types::{HOST_BEHIND_SOURCE, ValueItem, ValueKind};
use hq_db::Database;
use hq_db::host_builds::{self, HostBuild};

use super::{Build, FRESH_SECS, Standing, label, sequence, short, standing};
use crate::agent_host::AgentHostError;

/// How many builds behind HQ a host must be before that alone is raised: about a day of merges at
/// the present pace.
pub const BEHIND_MIN_BUILDS: u64 = 25;
/// Longest a computer's name is carried into an item, in characters.
const MAX_NAME: usize = 60;

/// Why a host's item is raised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stale {
    /// It refused something HQ asked for because it is too old to do it.
    Refused,
    /// It answered, but too old to say which commit it was built from.
    TooOld,
    /// It runs an older build of the same line, this many builds back.
    Behind(u64),
    /// It runs an older line than HQ.
    OlderLine,
}

/// Whether a call's failure means the host is older than HQ, not that it is unreachable or broke.
pub fn is_refusal(error: &AgentHostError) -> bool {
    error.unknown_field().is_some()
        || matches!(
            error,
            AgentHostError::Api { code, .. }
                if matches!(code.as_str(), "host_too_old" | "gate_denied" | "unknown_method")
        )
}

/// What the last look at `row` says. `None`: no fresh answer, so nothing is known (a host that is
/// asleep neither raises nor settles). `Some(None)`: it answered and is not behind enough to say.
fn look(row: &HostBuild, own: &Build, now: i64) -> Option<Option<Stale>> {
    if !row.reachable || now - row.checked_at > FRESH_SECS {
        return None;
    }
    if row.refused_at.is_some() {
        return Some(Some(Stale::Refused));
    }
    let host = Build {
        version: row.version.clone(),
        git_sha: row.git_sha.clone(),
    };
    if host.git_sha.is_empty() && !host.version.is_empty() && host.version != own.version {
        return Some(Some(Stale::TooOld));
    }
    if standing(own, &host) != Standing::Behind {
        return Some(None);
    }
    let gap = match (sequence(&own.version), sequence(&host.version)) {
        (Some(o), Some(h)) if o.len() == h.len() && o[..o.len() - 1] == h[..h.len() - 1] => {
            o[o.len() - 1].saturating_sub(h[h.len() - 1])
        }
        _ => return Some(Some(Stale::OlderLine)),
    };
    Some((gap >= BEHIND_MIN_BUILDS).then_some(Stale::Behind(gap)))
}

/// Whether the last fresh look at `row` says it is too old for what HQ asks of it: the same test
/// that raises the out-of-date item, so the night read and that item never disagree.
pub fn is_stale(row: &HostBuild, own: &Build, now: i64) -> bool {
    look(row, own, now).flatten().is_some()
}

fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect()
}

/// The item for one host: the computer, the two builds and how to update it.
pub fn item_for(row: &HostBuild, own: &Build, why: Stale) -> ValueItem {
    let name = plain(label(&row.host));
    let theirs = short(&row.version, &row.git_sha);
    let ours = short(&own.version, &own.git_sha);
    let (title, said) = match why {
        Stale::Refused => (
            "is out of date",
            format!(
                "It refused something HQ asked for because it is too old to do it. It runs \
                 {theirs}; HQ runs {ours}."
            ),
        ),
        Stale::TooOld => (
            "is out of date",
            format!("It is too old to say which build it runs ({theirs}). HQ runs {ours}."),
        ),
        Stale::Behind(n) => (
            "is out of date",
            format!("It runs {theirs}, {n} builds behind HQ's {ours}."),
        ),
        Stale::OlderLine => (
            "is out of date",
            format!("It runs {theirs}, an older release line than HQ's {ours}."),
        ),
    };
    let subject = if hq_core::config::is_own_host(&row.host) {
        format!("The host on this computer {title}")
    } else {
        format!("The host on {name} {title}")
    };
    let how = if crate::host_update::keeps_others_current() {
        "HQ could not update it by itself"
    } else {
        "it asks you once before it changes anything"
    };
    let mut item = ValueItem::new(
        HOST_BEHIND_SOURCE,
        ValueKind::Fyi,
        subject,
        format!(
            "{said} Newer things HQ can do there may be refused until it is updated. Say \
             \"update the host on {name}\" to HQ in chat (host_update); {how}."
        ),
    );
    item.dedup_key = Some(hq_db::host_behind::key(&row.host));
    item
}

/// Raises an item for every host that is behind and settles the ones that are not. Returns how
/// many were raised and how many left. `stuck` names hosts HQ has tried to update for days, which
/// are raised although HQ keeps them current.
pub fn pass(
    db: &Database,
    own: &Build,
    stuck: &HashSet<String>,
    now: i64,
) -> Result<(usize, usize)> {
    pass_except(db, own, now, |host| {
        !stuck.contains(host) && crate::host_update::keep::sees_to(host)
    })
}

/// [`pass`] that says nothing about a host `seen_to` names: HQ is updating it.
fn pass_except(
    db: &Database,
    own: &Build,
    now: i64,
    seen_to: impl Fn(&str) -> bool,
) -> Result<(usize, usize)> {
    let rows = host_builds::list(db)?;
    let mut settled = HashSet::new();
    let mut raised = 0;
    for row in &rows {
        match look(row, own, now) {
            Some(Some(_)) if seen_to(&row.host) => {}
            Some(Some(why)) => {
                hq_db::value_items::emit(db, &item_for(row, own, why))?;
                raised += 1;
            }
            Some(None) => {
                settled.insert(row.host.clone());
            }
            None => {}
        }
    }
    let left = hq_db::host_behind::settle(db, &settled, chrono::Utc::now())?;
    Ok((raised, left))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000_000;

    fn own() -> Build {
        Build {
            version: "0.9.1-main.1090".into(),
            git_sha: "aaaaaaa1111111".into(),
        }
    }

    fn row(host: &str, version: &str, sha: &str) -> HostBuild {
        HostBuild {
            host: host.into(),
            version: version.into(),
            git_sha: sha.into(),
            reachable: true,
            checked_at: NOW - 60,
            answered_at: Some(NOW - 60),
            refused_at: None,
        }
    }

    #[test]
    fn a_build_or_two_behind_says_nothing_but_a_day_of_merges_does() {
        let near = row("mac", "0.9.1-main.1070", "bbbbbbb2222222");
        assert_eq!(look(&near, &own(), NOW), Some(None));
        let far = row("mac", "0.9.1-main.1000", "bbbbbbb2222222");
        assert_eq!(look(&far, &own(), NOW), Some(Some(Stale::Behind(90))));
        let edge = row("mac", "0.9.1-main.1065", "bbbbbbb2222222");
        assert_eq!(look(&edge, &own(), NOW), Some(Some(Stale::Behind(25))));
    }

    #[test]
    fn the_same_build_ahead_or_a_source_build_say_nothing() {
        for r in [
            row("mac", "0.9.1-main.1090", "aaaaaaa1"),
            row("mac", "0.9.1-main.1100", "ccccccc3333333"),
            row("mac", "0.9.1", "ddddddd4444444"),
        ] {
            assert_eq!(look(&r, &own(), NOW), Some(None), "{r:?}");
        }
    }

    #[test]
    fn a_host_too_old_to_name_its_commit_and_an_older_line_are_raised() {
        let old = row("mac", "0.9.0-main.900", "");
        assert_eq!(look(&old, &own(), NOW), Some(Some(Stale::TooOld)));
        let line = row("mac", "0.8.9-main.1085", "bbbbbbb2222222");
        assert_eq!(look(&line, &own(), NOW), Some(Some(Stale::OlderLine)));
    }

    #[test]
    fn a_refusal_raises_even_on_a_near_build_and_a_silent_or_old_look_knows_nothing() {
        let mut refused = row("mac", "0.9.1-main.1088", "bbbbbbb2222222");
        refused.refused_at = Some(NOW - 30);
        assert_eq!(look(&refused, &own(), NOW), Some(Some(Stale::Refused)));
        let mut silent = refused.clone();
        silent.reachable = false;
        assert_eq!(look(&silent, &own(), NOW), None);
        let mut stale_look = refused;
        stale_look.checked_at = NOW - FRESH_SECS - 1;
        assert_eq!(look(&stale_look, &own(), NOW), None);
    }

    #[test]
    fn only_a_gate_refusal_counts_as_too_old() {
        let api = |code: &str| AgentHostError::Api {
            code: code.into(),
            message: "m".into(),
        };
        assert!(is_refusal(&api("gate_denied")));
        assert!(is_refusal(&api("host_too_old")));
        assert!(is_refusal(&api("unknown_method")));
        assert!(!is_refusal(&api("bad_request")));
        // A field the host does not know is a host older than HQ; any other bad parameter is not.
        let field = |message: &str| AgentHostError::Api {
            code: "invalid_params".into(),
            message: message.into(),
        };
        assert!(is_refusal(&field(
            "unknown field `replace`, expected one of `path`"
        )));
        assert!(!is_refusal(&field("missing field `path`")));
        assert!(!is_refusal(&AgentHostError::Unreachable {
            host: "mac".into(),
            detail: "asleep".into()
        }));
    }

    #[test]
    fn the_item_names_the_computer_and_both_builds_and_offers_the_update() {
        let r = row("mac", "0.9.1-main.1000", "bbbbbbb2222222");
        let item = item_for(&r, &own(), Stale::Behind(90));
        assert_eq!(item.title, "The host on mac is out of date");
        assert!(
            item.body
                .contains("main.1000, 90 builds behind HQ's main.1090")
        );
        assert!(item.body.contains("\"update the host on mac\""));
        assert!(item.body.contains("could not update it by itself"));
        assert_eq!(item.dedup_key.as_deref(), Some("host-behind:mac"));
        assert_eq!(item.kind, ValueKind::Fyi);
        assert!(item.is_device_only() && item.counts_against_nudge_budget());
        let native = row("native", "0.9.1-main.1000", "bbbbbbb2222222");
        assert!(
            item_for(&native, &own(), Stale::Refused)
                .title
                .starts_with("The host on this computer")
        );
    }

    #[test]
    fn a_name_is_stripped_of_control_characters_and_cut() {
        let long = format!("mac\u{7}{}", "x".repeat(200));
        let r = row(&long, "0.9.1-main.1000", "bbbbbbb2222222");
        let item = item_for(&r, &own(), Stale::Refused);
        assert!(!item.title.contains('\u{7}') && !item.body.contains('\u{7}'));
        assert!(item.title.chars().count() < 100);
    }

    #[test]
    fn a_behind_host_is_raised_once_and_leaves_when_it_catches_up() {
        let db = Database::open_memory().unwrap();
        host_builds::note_answered(&db, "mac", "0.9.1-main.1000", "bbbbbbb2222222", NOW - 60)
            .unwrap();
        host_builds::note_answered(&db, "office", "0.9.1-main.1089", "ccccccc3333333", NOW - 60)
            .unwrap();
        assert_eq!(pass_except(&db, &own(), NOW, |_| false).unwrap(), (1, 0));
        // Asked again: still one item, not two.
        pass_except(&db, &own(), NOW + 600, |_| false).unwrap();
        let open = |db: &Database| -> i64 {
            db.with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM value_items WHERE source_task = 'host_behind' \
                     AND state = 'pending'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
        };
        assert_eq!(open(&db), 1);
        // A host that goes quiet keeps its item.
        host_builds::note_silent(&db, "mac", NOW + 700).unwrap();
        assert_eq!(pass_except(&db, &own(), NOW + 710, |_| false).unwrap().1, 0);
        assert_eq!(open(&db), 1);
        // Updated: it answers on a current build and the item leaves.
        host_builds::note_answered(&db, "mac", "0.9.1-main.1090", "aaaaaaa1111111", NOW + 800)
            .unwrap();
        assert_eq!(pass_except(&db, &own(), NOW + 810, |_| false).unwrap().1, 1);
        assert_eq!(open(&db), 0);
    }

    #[test]
    fn a_refusal_marked_by_the_desktop_look_raises_and_a_look_that_works_settles_it() {
        let db = Database::open_memory().unwrap();
        host_builds::note_answered(&db, "mac", "0.9.1-main.1088", "bbbbbbb2222222", NOW - 60)
            .unwrap();
        assert_eq!(pass_except(&db, &own(), NOW, |_| false).unwrap(), (0, 0));
        host_builds::note_refused(&db, "mac", NOW).unwrap();
        assert_eq!(
            pass_except(&db, &own(), NOW + 10, |_| false).unwrap(),
            (1, 0)
        );
        host_builds::clear_refused(&db, "mac").unwrap();
        assert_eq!(
            pass_except(&db, &own(), NOW + 20, |_| false).unwrap(),
            (0, 1)
        );
    }
}
