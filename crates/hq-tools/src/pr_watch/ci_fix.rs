//! The guards in front of an automatic CI fix. A real failure on a pull request HQ published does
//! not start a model turn: [`judge`] decides, from stored facts only, whether a fix builder may be
//! started and what the owner is told when it may not. Three guards, then one claimed round:
//!
//! 1. the pull request has had [`words::MAX_CI_FIX_ROUNDS`] fix rounds already (`ci:<repo>#<n>`);
//! 2. the failure has the same fingerprint as the last one HQ tried to fix, so the fix did not
//!    work or CI is broken in a way a fix does not touch;
//! 3. the same check also fails on the repository's default branch, so the change is not at fault.
//!
//! Every stop is recorded (`ci-parked:<repo>#<n>`), so a pull request is spoken about once; later
//! failures on it are [`Verdict::Silent`]. The CI output is only read as lines to fingerprint:
//! nothing here follows an instruction in it, and nothing here merges, pushes or starts anything.

use anyhow::Result;
use hq_db::pr_watch_wakes::Wake;
use hq_db::{Database, auto_fix_rounds, pr_watches};

use super::react::CiAccess;
use super::wake::{self as words, MAX_CI_FIX_ROUNDS};

/// Why HQ stopped fixing a pull request by itself. The owner's one line is worded from this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// The fix rounds for this pull request are used up.
    Rounds,
    /// The same failure came back after a fix attempt.
    SameError,
    /// The same checks fail on the default branch; the names are the ones both share.
    BaseBroken(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Start a fix builder. `round` is the one just claimed (1-based).
    Spawn { round: u32, signature: String },
    /// Stop, and tell the owner once.
    Stop(Stop),
    /// Stopped before and told: say nothing more.
    Silent,
}

pub fn round_key(repo: &str, number: u64) -> String {
    format!("ci:{}#{number}", repo.to_ascii_lowercase())
}

fn stopped_key(repo: &str, number: u64) -> String {
    format!("ci-stopped:{}#{number}", repo.to_ascii_lowercase())
}

/// Fix rounds already used on a pull request.
pub fn rounds_used(db: &Database, repo: &str, number: u64) -> u32 {
    auto_fix_rounds::count(db, &round_key(repo, number)).unwrap_or(MAX_CI_FIX_ROUNDS)
}

/// Records that HQ stopped on this pull request. `true` the first time, so the owner is told once.
pub fn note_stopped(db: &Database, repo: &str, number: u64, now: i64) -> bool {
    matches!(
        auto_fix_rounds::try_claim_round(db, &stopped_key(repo, number), 1, now),
        Ok(Ok(_))
    )
}

fn plain(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Undoes a [`Verdict::Spawn`] whose fix never started, so the same failure can be judged again:
/// the round is given back and the watch forgets the fingerprint it had just learned. `before` is
/// the fingerprint the watch held until then.
pub fn give_back(db: &Database, wake: &Wake, before: Option<&str>, now: i64) -> Result<()> {
    auto_fix_rounds::give_back_round(db, &round_key(&wake.repo, wake.number), now)?;
    pr_watches::set_signature(db, &wake.watch_id, before)
}

/// Decides one real failure. `tail` is the failure output as lines. Claims the fix round when it
/// says [`Verdict::Spawn`]; a stop is recorded when it is first reached. A guard that cannot be
/// checked (the default branch could not be read) does not stop a fix: the round cap still does.
pub async fn judge(
    db: &Database,
    ci: &dyn CiAccess,
    wake: &Wake,
    tail: &[String],
    now: i64,
) -> Result<Verdict> {
    let stop = |db: &Database, why: Stop| {
        if note_stopped(db, &wake.repo, wake.number, now) {
            Verdict::Stop(why)
        } else {
            Verdict::Silent
        }
    };
    if auto_fix_rounds::count(db, &stopped_key(&wake.repo, wake.number))? > 0 {
        return Ok(Verdict::Silent);
    }
    // Guard 1: the pull request's own cap, across every commit it has had.
    if rounds_used(db, &wake.repo, wake.number) >= MAX_CI_FIX_ROUNDS {
        return Ok(stop(db, Stop::Rounds));
    }
    // Guard 2: the same failure after a fix attempt.
    let signature = words::failure_signature(&wake.checks, tail);
    let watch = pr_watches::get(db, &wake.watch_id)?;
    if watch
        .as_ref()
        .and_then(|w| w.last_signature.as_deref())
        .is_some_and(|last| last == signature)
    {
        return Ok(stop(db, Stop::SameError));
    }
    // Guard 3: broken on the default branch too, so a fix on this branch cannot help.
    if let Ok(broken) = ci.base_failing_checks(&wake.repo).await {
        let failing: Vec<String> = broken.iter().map(|n| plain(n)).collect();
        let shared: Vec<String> = wake
            .checks
            .iter()
            .filter(|c| failing.contains(&plain(c)))
            .cloned()
            .collect();
        if !shared.is_empty() {
            return Ok(stop(db, Stop::BaseBroken(shared)));
        }
    }
    match auto_fix_rounds::try_claim_round(
        db,
        &round_key(&wake.repo, wake.number),
        MAX_CI_FIX_ROUNDS,
        now,
    )? {
        Ok(round) => {
            if let Some(w) = watch {
                pr_watches::set_signature(db, &w.id, Some(&signature))?;
            }
            Ok(Verdict::Spawn { round, signature })
        }
        Err(_) => Ok(stop(db, Stop::Rounds)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use hq_db::pr_watches::{NewWatch, WatchedPr};
    use serde_json::Value;

    struct Base(Result<Vec<String>, String>);

    #[async_trait]
    impl CiAccess for Base {
        async fn failure_tail(&self, _: &str, _: u64) -> Result<Value> {
            unreachable!("the guards never read the failure themselves")
        }
        async fn rerun(&self, _: &str, _: &str) -> Result<()> {
            unreachable!("the guards never re-run anything")
        }
        async fn base_failing_checks(&self, _: &str) -> Result<Vec<String>> {
            self.0.clone().map_err(|e| anyhow::anyhow!(e))
        }
    }

    fn healthy() -> Base {
        Base(Ok(Vec::new()))
    }

    fn db_with_watch() -> Database {
        let db = Database::open_memory().unwrap();
        let prs = [WatchedPr {
            repo: "acme/app".into(),
            number: 7,
            state: "failed".into(),
        }];
        pr_watches::create(
            &db,
            &NewWatch {
                id: "w1",
                prs: &prs,
                host: None,
                created_at: 1,
                expires_at: 99,
                first_check_at: 2,
                owner_thread: Some("th-1"),
                branch: Some("hq/fix"),
                task_id: Some("HQ-1"),
                last_signature: None,
            },
            5,
        )
        .unwrap();
        db
    }

    fn wake(sha: &str, checks: &[&str]) -> Wake {
        Wake {
            id: format!("wk-{sha}"),
            watch_id: "w1".into(),
            owner_thread: Some("th-1".into()),
            repo: "acme/app".into(),
            number: 7,
            outcome: "failed".into(),
            sha: sha.into(),
            attempt: 0,
            checks: checks.iter().map(|c| c.to_string()).collect(),
            others: vec![],
            host: None,
            created_at: 5,
        }
    }

    fn tail(line: &str) -> Vec<String> {
        vec!["[clippy / run]".into(), line.into()]
    }

    #[tokio::test]
    async fn a_first_real_failure_claims_round_one_and_remembers_its_fingerprint() {
        let db = db_with_watch();
        let v = judge(
            &db,
            &healthy(),
            &wake("a1", &["clippy"]),
            &tail("error[E1]: x"),
            10,
        )
        .await
        .unwrap();
        let Verdict::Spawn { round, signature } = v else {
            panic!("{v:?}")
        };
        assert_eq!(round, 1);
        assert_eq!(rounds_used(&db, "acme/app", 7), 1);
        let stored = pr_watches::get(&db, "w1").unwrap().unwrap().last_signature;
        assert_eq!(stored.as_deref(), Some(signature.as_str()));
    }

    #[tokio::test]
    async fn guard_one_stops_at_the_cap_and_speaks_once() {
        let db = db_with_watch();
        let ci = healthy();
        for (n, line) in [(1, "error: one"), (2, "error: two")] {
            let v = judge(
                &db,
                &ci,
                &wake(&format!("s{n}"), &["clippy"]),
                &tail(line),
                10,
            )
            .await
            .unwrap();
            assert!(
                matches!(v, Verdict::Spawn { round, .. } if round == n),
                "{v:?}"
            );
        }
        let third = judge(
            &db,
            &ci,
            &wake("s3", &["clippy"]),
            &tail("error: three"),
            11,
        )
        .await
        .unwrap();
        assert_eq!(third, Verdict::Stop(Stop::Rounds));
        let fourth = judge(&db, &ci, &wake("s4", &["clippy"]), &tail("error: four"), 12)
            .await
            .unwrap();
        assert_eq!(fourth, Verdict::Silent, "the owner is told once");
        assert_eq!(rounds_used(&db, "acme/app", 7), 2, "never a third round");
    }

    #[tokio::test]
    async fn guard_two_stops_when_the_same_error_comes_back_after_a_fix() {
        let db = db_with_watch();
        let ci = healthy();
        let first = judge(
            &db,
            &ci,
            &wake("a1", &["clippy"]),
            &tail("error[E1]: x at line 4"),
            10,
        )
        .await
        .unwrap();
        assert!(matches!(first, Verdict::Spawn { .. }));
        // A new commit, a new line number, the same error.
        let again = judge(
            &db,
            &ci,
            &wake("a2", &["clippy"]),
            &tail("error[E1]: x at line 9"),
            20,
        )
        .await
        .unwrap();
        assert_eq!(again, Verdict::Stop(Stop::SameError));
        assert_eq!(rounds_used(&db, "acme/app", 7), 1, "a stop claims no round");
    }

    #[tokio::test]
    async fn a_different_error_after_a_fix_gets_the_second_round() {
        let db = db_with_watch();
        let ci = healthy();
        judge(
            &db,
            &ci,
            &wake("a1", &["clippy"]),
            &tail("error[E1]: x"),
            10,
        )
        .await
        .unwrap();
        let v = judge(
            &db,
            &ci,
            &wake("a2", &["clippy"]),
            &tail("error[E2]: y"),
            20,
        )
        .await
        .unwrap();
        assert!(matches!(v, Verdict::Spawn { round: 2, .. }), "{v:?}");
    }

    #[tokio::test]
    async fn guard_three_does_not_spawn_when_the_default_branch_fails_the_same_check() {
        let db = db_with_watch();
        let broken = Base(Ok(vec!["Clippy".into(), "other".into()]));
        let v = judge(
            &db,
            &broken,
            &wake("a1", &["clippy"]),
            &tail("error: x"),
            10,
        )
        .await
        .unwrap();
        assert_eq!(v, Verdict::Stop(Stop::BaseBroken(vec!["clippy".into()])));
        assert_eq!(rounds_used(&db, "acme/app", 7), 0, "no round was spent");
        // Another check failing on main is not this pull request's failure.
        let db = db_with_watch();
        let elsewhere = Base(Ok(vec!["docs".into()]));
        let v = judge(
            &db,
            &elsewhere,
            &wake("a1", &["clippy"]),
            &tail("error: x"),
            10,
        )
        .await
        .unwrap();
        assert!(matches!(v, Verdict::Spawn { .. }), "{v:?}");
    }

    #[tokio::test]
    async fn an_unreadable_default_branch_does_not_stop_a_fix() {
        let db = db_with_watch();
        let unknown = Base(Err("no network".into()));
        let v = judge(
            &db,
            &unknown,
            &wake("a1", &["clippy"]),
            &tail("error: x"),
            10,
        )
        .await
        .unwrap();
        assert!(matches!(v, Verdict::Spawn { round: 1, .. }), "{v:?}");
    }
}
