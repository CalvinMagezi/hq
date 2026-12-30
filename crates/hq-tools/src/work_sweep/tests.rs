//! The sweep over a made-up repository.

use super::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

const REPO: &str = "example/app";
const TTL: i64 = 900;

#[derive(Default)]
struct Fake {
    pulls: Vec<PullRequest>,
    commits: HashMap<i64, Vec<Commit>>,
    reads: AtomicUsize,
    down: bool,
}

#[async_trait]
impl Forge for Fake {
    async fn pulls(&self, _repo: &str) -> Result<Vec<PullRequest>> {
        if self.down {
            anyhow::bail!("offline");
        }
        Ok(self.pulls.clone())
    }

    async fn commits(&self, _repo: &str, number: i64) -> Result<Vec<Commit>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Ok(self.commits.get(&number).cloned().unwrap_or_default())
    }
}

fn pr(number: i64, body: &str) -> PullRequest {
    PullRequest {
        number,
        head_sha: format!("sha-{number}"),
        branch: format!("topic-{number}"),
        body: body.to_string(),
        merged: false,
    }
}

fn setup() -> (Database, t::Task) {
    let db = Database::open_memory().unwrap();
    let task = db
        .with_conn(|c| {
            let space = t::create_space(c, "s-sweep", "Home", "home")?;
            let initiative =
                t::create_initiative(c, "in-sweep", &space.id, None, "House", "house", "HOUSE")?;
            let new = t::NewTask {
                title: "Fix the door",
                description: "",
                priority: None,
                due_date: None,
                start_date: None,
                parent_task_id: None,
                tags: &[],
                assignees: &[],
                created_by: "web",
                external_id: None,
                estimate_minutes: None,
                long_horizon: false,
            };
            t::create_task(c, "tk-sweep", &initiative.id, &new)
        })
        .unwrap();
    (db, task)
}

#[tokio::test]
async fn a_pull_request_naming_a_free_task_is_recorded_and_changes_nothing_else() {
    let (db, task) = setup();
    let forge = Fake {
        pulls: vec![
            pr(1, &format!("HQ-Task: {}", task.display_id)),
            pr(2, "no line"),
        ],
        ..Default::default()
    };
    let repos = [REPO.to_string()];
    let swept = sweep(&db, &forge, &repos, TTL).await.unwrap();
    assert_eq!((swept.unheld, swept.unnamed, swept.matched), (1, 1, 0));
    db.with_conn(|c| {
        let found = t::unheld_for_task(c, &task.id)?;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].number, 1);
        assert_eq!(t::get_task(c, &task.id)?.unwrap().status, task.status);
        assert!(t::list_comments(c, &task.id)?.is_empty());
        Ok(())
    })
    .unwrap();

    // A claim made afterwards covers it on the next pass, and then it is not read again.
    db.with_conn(|c| {
        let who = t::LeaseIdentity {
            actor: "pr_builder",
            ..Default::default()
        };
        t::claim(c, &task.id, &who, TTL, false)
    })
    .unwrap();
    let swept = sweep(&db, &forge, &repos, TTL).await.unwrap();
    assert_eq!((swept.matched, swept.unnamed), (1, 1));
    let before = forge.reads.load(Ordering::SeqCst);
    sweep(&db, &forge, &repos, TTL).await.unwrap();
    assert_eq!(forge.reads.load(Ordering::SeqCst), before + 1);
}

#[tokio::test]
async fn a_repository_that_cannot_be_read_keeps_what_was_known() {
    let (db, task) = setup();
    let mut forge = Fake {
        pulls: vec![pr(1, &format!("HQ-Task: {}", task.display_id))],
        ..Default::default()
    };
    let repos = [REPO.to_string(), "not a repo".to_string()];
    sweep(&db, &forge, &repos, TTL).await.unwrap();
    forge.down = true;
    let swept = sweep(&db, &forge, &repos, TTL).await.unwrap();
    assert_eq!(swept.failed, 1);
    let kept = db.with_conn(|c| t::unheld_for_task(c, &task.id)).unwrap();
    assert_eq!(kept.len(), 1);
}
