//! Workflow runs, and whose change they ran for.
//!
//! A pull request from somebody else's copy of a repository runs in the repository itself: the
//! run's title, its workflow and job names and every line of its log are then that person's text.
//! HQ treats CI of the owner's repositories as inside text, so these reads say when it is not.

use super::{MAX_OUTPUT_CHARS, TRUNCATED_MARK, cap_to, limit, read_json, repo};
use anyhow::Result;
use serde_json::{Value, json};

/// The reply field that says a run was for a change from outside the repository.
pub(super) const FROM_FORK: &str = "from_fork";

/// Whether any of `runs` ran a change that does not live in `repo`. A run whose origin GitHub no
/// longer names (the copy was deleted) counts.
pub(super) fn any_from_fork(runs: &[Value], repo: &str) -> bool {
    runs.iter().any(|run| {
        !run["head_repository"]["full_name"]
            .as_str()
            .is_some_and(|home| home.eq_ignore_ascii_case(repo))
    })
}

/// Whether the reply of a CI read may hold text an outsider wrote: it says a run was for a fork, or
/// it was cut and so cannot be judged. The words in a log can only make this stricter.
pub fn has_outside_ci_text(reply: &str) -> bool {
    // A reply may arrive as JSON inside a JSON string: the escapes and the spaces do not matter.
    let plain: String = reply
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\\')
        .collect();
    let says = |field: &str| plain.contains(&format!("\"{field}\":true"));
    says(FROM_FORK)
        || says("fork")
        || plain.contains("\"head_repository\":null")
        || reply.contains(TRUNCATED_MARK.trim())
}

/// `run_list`: the newest workflow runs, one short row each. The title and branch of a run for a
/// fork are left out, so the list never carries an outsider's words.
pub(super) async fn run_list(args: &Value) -> Result<Value> {
    let repo = repo(args)?;
    let per = limit(args);
    let body = read_json(&format!("repos/{repo}/actions/runs?per_page={per}")).await?;
    let list = serde_json::to_string(&rows(&body, &repo))?;
    Ok(json!({ "output": cap_to(list, MAX_OUTPUT_CHARS) }))
}

fn rows(body: &Value, repo: &str) -> Vec<Value> {
    let runs = body["workflow_runs"].as_array();
    runs.into_iter()
        .flatten()
        .map(|run| {
            let mut row = json!({
                "id": run["id"],
                "event": run["event"],
                "status": run["status"],
                "conclusion": run["conclusion"],
                "commit": run["head_sha"],
                "created_at": run["created_at"],
            });
            if any_from_fork(std::slice::from_ref(run), repo) {
                row["outside_change"] = json!("title and branch left out");
            } else {
                row["workflow"] = run["name"].clone();
                row["title"] = run["display_title"].clone();
                row["branch"] = run["head_branch"].clone();
            }
            row
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(home: Value) -> Value {
        json!({
            "id": 7, "name": "CI", "display_title": "Fix it", "head_branch": "main",
            "head_sha": "abc", "event": "pull_request", "status": "completed",
            "conclusion": "failure", "head_repository": home,
        })
    }

    #[test]
    fn a_run_is_the_repositorys_own_only_when_github_says_so() {
        let own = run(json!({"full_name": "O/r", "fork": false}));
        assert!(!any_from_fork(std::slice::from_ref(&own), "o/R"));
        for outside in [
            run(json!({"full_name": "x/r", "fork": true})),
            run(Value::Null),
        ] {
            assert!(any_from_fork(&[own.clone(), outside], "o/r"));
        }
        assert!(!any_from_fork(&[], "o/r"));
    }

    #[test]
    fn the_list_leaves_out_the_words_of_a_forks_run() {
        let body = json!({"workflow_runs": [
            run(json!({"full_name": "o/r"})),
            run(json!({"full_name": "x/r", "fork": true})),
        ]});
        let rows = rows(&body, "o/r");
        assert_eq!(rows[0]["title"], "Fix it");
        assert_eq!(rows[1]["conclusion"], "failure");
        assert!(rows[1].get("title").is_none() && rows[1].get("branch").is_none());
        assert!(!has_outside_ci_text(&json!(rows).to_string()));
    }

    #[test]
    fn a_reply_from_a_fork_or_cut_short_holds_outside_text() {
        for outside in [
            json!({"from_fork": true, "jobs": []}).to_string(),
            json!({"output": run(json!({"full_name": "x/r", "fork": true})).to_string()})
                .to_string(),
            json!({"output": run(Value::Null).to_string()}).to_string(),
            serde_json::to_string_pretty(&json!({"head_repository": {"fork": true}})).unwrap(),
            json!({"output": format!("{{\"workflow_runs\":[{TRUNCATED_MARK}")}).to_string(),
        ] {
            assert!(has_outside_ci_text(&outside), "{outside}");
        }
        for own in [
            json!({"output": run(json!({"full_name": "o/r", "fork": false})).to_string()})
                .to_string(),
            json!({"jobs": [{"name": "ci", "truncated": true}]}).to_string(),
        ] {
            assert!(!has_outside_ci_text(&own), "{own}");
        }
    }
}
