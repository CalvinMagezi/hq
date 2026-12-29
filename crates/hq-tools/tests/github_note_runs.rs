//! When HQ's own GitHub sign-in cannot see a repository, `github_read` names a call that looks
//! again with a computer's sign-in. That call has to be one a chat runs with no approval card, or
//! the note sends HQ into a wait.

use hq_tools::host_run::{RunSetting, runs_unasked};
use serde_json::json;

#[test]
fn a_chat_reads_a_repository_on_a_computer_with_no_card() {
    let chat = RunSetting {
        attended: true,
        work_folder: false,
    };
    for argv in [
        json!(["gh", "repo", "view", "owner/repo"]),
        json!(["gh", "api", "repos/owner/repo/commits?per_page=5"]),
    ] {
        let args = json!({"host": "laptop", "cwd": "/Users/alice/project", "argv": argv});
        assert!(runs_unasked(&args, chat), "{argv}");
    }
}
