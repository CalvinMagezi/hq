//! Whether what a push or a pull request sends stays with the owner.
//!
//! A feature branch in a private repository nobody else can open is not shared with anybody, and
//! it can be deleted again, so it needs no card. GitHub is asked each time, on the computer that
//! pushes and with the login there, because a repository can be opened up or shared at any moment.
//! No answer, or one that cannot be read, counts as shared: the owner is asked.
//!
//! HQ's own repository is public, and the owner said a feature branch may go there with no card.
//! What it sends is then read for their private details as well as for keys (`outbound.rs`). A pull
//! request there still asks.

use serde_json::Value;

use hq_core::config::{HqConfig, TelegramUserEntry, TelegramUserRole};

use super::arg_str;
use crate::agent_host::{ExecAsk, ExecWall, blocking};

/// Set by governance on a pull request it let through because of this, never by a caller. It runs
/// behind the wall that leaves `gh` its login: a repository's settings are not to be trusted.
pub const OWN_REPO_ARG: &str = "_hq_native_own_repo";
const ASK_TIMEOUT_SECS: u64 = 30;
/// What `gh` fills in from the folder: the repository a pull request there goes to.
const THIS_REPO: &str = "{owner}/{repo}";
const FACTS: &str = r#""\(.private) \(.owner.type)""#;
/// The answer of a private repository that belongs to a person, not an organisation.
const PRIVATE: &str = "true User";

/// Whether only the owner can see the repository: `project` (`owner/name`), or the one a pull
/// request from this folder goes to.
pub async fn only_the_owner_sees(args: &Value, project: Option<&str>) -> bool {
    let repo = project.unwrap_or(THIS_REPO).to_string();
    #[cfg(feature = "test-support")]
    if let Some(answer) = test_answer(project.unwrap_or(&arg_str(args, "cwd"))) {
        return answer;
    }
    let (named, cwd) = (
        arg_str(args, "host").trim().to_string(),
        arg_str(args, "cwd"),
    );
    blocking(move || {
        let Ok(host) = crate::agent_host::host(Some(&named)) else {
            return false;
        };
        let mut ask = |path: String, jq: &str| {
            host.exec(&ExecAsk {
                argv: ["gh", "api", &path, "--jq", jq].map(String::from).to_vec(),
                cwd: cwd.clone(),
                timeout_secs: Some(ASK_TIMEOUT_SECS),
                wall: Some(ExecWall::Logins),
            })
            .ok()
            .filter(|done| done.exit_code == Some(0))
            .map(|done| done.stdout)
        };
        alone(&repo, &mut ask)
    })
    .await
    .unwrap_or(false)
}

/// Whether `project` is the repository HQ's own releases come from (`agent_host.update.repo`).
pub fn is_hqs_own(project: &str) -> bool {
    HqConfig::load_cached().is_ok_and(|c| c.agent_host.update.repo().eq_ignore_ascii_case(project))
}

/// The names the settings know the owner by.
pub(super) fn owner_names(config: &HqConfig) -> Vec<String> {
    let owner = |u: &&TelegramUserEntry| u.role == TelegramUserRole::Owner;
    let relay = config.relay.telegram_users.iter().filter(owner);
    let relay = relay.map(|u| u.name.clone());
    relay.chain(config.intake.owner_names.clone()).collect()
}

/// Whether `args` is one plain `gh pr create` that names no reviewer and no other repository.
pub fn opens_pull_request(args: &Value) -> bool {
    let gh = super::words(args).is_some_and(|w| w.first().is_some_and(|p| p == "gh"));
    gh && super::walk_away::kind(args) == Some(super::walk_away::Kind::PullRequest)
}

/// Called by governance on a pull request it let through with no card.
pub fn mark_pull_request(args: &mut Value) {
    super::everyday::mark(args, OWN_REPO_ARG);
}

/// Whether governance let exactly this pull request through.
pub(super) fn marked_pull_request(args: &Value) -> bool {
    super::everyday::marked(args, OWN_REPO_ARG)
}

/// Private, a person's own, and nobody else was let in.
fn alone(repo: &str, ask: &mut dyn FnMut(String, &str) -> Option<String>) -> bool {
    let mut says = |path: String, jq: &str, wanted: &str| {
        ask(path, jq).is_some_and(|answer| answer.trim() == wanted)
    };
    says(format!("repos/{repo}"), FACTS, PRIVATE)
        && says(format!("repos/{repo}/collaborators"), "length", "1")
        && says(format!("repos/{repo}/invitations"), "length", "0")
}

#[cfg(feature = "test-support")]
static TEST_ANSWERS: std::sync::Mutex<Vec<(String, bool)>> = std::sync::Mutex::new(Vec::new());

#[cfg(feature = "test-support")]
fn test_answer(repo: &str) -> Option<bool> {
    let all = TEST_ANSWERS.lock().unwrap();
    all.iter().find(|(r, _)| r == repo).map(|(_, a)| *a)
}

/// Makes [`only_the_owner_sees`] answer `alone` for `project`, or for pull requests from a folder,
/// in this process.
#[cfg(feature = "test-support")]
pub fn set_test_alone(project: &str, alone: bool) {
    let mut all = TEST_ANSWERS.lock().unwrap();
    all.retain(|(r, _)| r != project);
    all.push((project.to_string(), alone));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(facts: Option<&str>, people: Option<&str>, invited: Option<&str>) -> bool {
        alone("acme/app", &mut |path, _| {
            match path.as_str() {
                "repos/acme/app" => facts,
                "repos/acme/app/collaborators" => people,
                "repos/acme/app/invitations" => invited,
                other => panic!("{other}"),
            }
            .map(|a| format!("{a}\n"))
        })
    }

    #[test]
    fn only_a_private_repository_with_nobody_else_in_it_is_the_owners_alone() {
        assert!(with(Some("true User"), Some("1"), Some("0")));
        assert!(!with(Some("false User"), Some("1"), Some("0")), "public");
        assert!(!with(Some("true Organization"), Some("1"), Some("0")));
        assert!(!with(Some("true User"), Some("2"), Some("0")), "shared");
        assert!(!with(Some("true User"), Some("1"), Some("1")), "invited");
        // GitHub could not be asked, or said something else.
        assert!(!with(None, Some("1"), Some("0")));
        assert!(!with(Some("true User"), None, Some("0")));
        assert!(!with(Some("true User"), Some("1"), None));
    }
}
