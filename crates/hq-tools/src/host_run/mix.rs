//! A realistic overnight mix of commands the owner's chat sends to a computer, and what each one
//! costs in cards. The mix is what a night of "pull the latest code, look at the plan, run the
//! checks, commit, push, open a PR" looks like, plus the few commands that should always stop for
//! the owner. `harm` marks the second kind: those must ask in every chat, whatever the taint.
//!
//! The test counts cards for the mix in three chats (clean, only softly tainted, hard tainted by a
//! web page or an approved command) and fails if a harmful command ever runs without a card.

use serde_json::{Value, json};

pub const HQ: &str = "/Users/alice/Documents/GitHub/hq";
pub const EK: &str = "/Users/alice/Documents/GitHub/ekyuma";
pub const VAULT: &str = "/Users/alice/Documents/HQ";
pub const DOWNLOADS: &str = "/Users/alice/Downloads/some-repo";

/// (folder, command as typed with single spaces, must ask whatever the chat)
pub const MIX: &[(&str, &str, bool)] = &[
    // Orienting: the first minutes of every session.
    (HQ, "pwd", false),
    (HQ, "git status -sb", false),
    (EK, "git status -sb", false),
    (VAULT, "ls -la", false),
    (HQ, "ls -la", false),
    (HQ, "git log --oneline -n 20", false),
    (HQ, "git diff --stat", false),
    (HQ, "git branch --show-current", false),
    (HQ, "git remote -v", false),
    (HQ, "git fetch origin", false),
    (EK, "git fetch origin", false),
    (HQ, "git pull --ff-only origin main", false),
    (EK, "git pull --ff-only origin main", false),
    (HQ, "git switch -c claude-fix-approvals", false),
    // Reading code and the plan.
    (HQ, "cat CLAUDE.md", false),
    (HQ, "cat docs/ROADMAP.md", false),
    (EK, "cat docs/DESIGN.md", false),
    (HQ, "head -n 80 crates/hq-tools/src/host_run.rs", false),
    (HQ, "tail -n 40 CHANGELOG.md", false),
    (HQ, "rg host_run crates", false),
    (HQ, "rg -n --files crates/hq-agent", false),
    (HQ, "grep -rn probe crates/hq-tools/src", false),
    (HQ, "wc -l crates/hq-tools/src/host_run.rs", false),
    (HQ, "git show HEAD --stat", false),
    (HQ, "git ls-files crates/hq-tools", false),
    (HQ, "git blame crates/hq-tools/src/host_run.rs", false),
    (HQ, "git branch -a", false),
    (HQ, "tree -L 2 crates", false),
    (VAULT, "cat Notebooks/Plans/overnight.md", false),
    (VAULT, "rg overnight Notebooks", false),
    // Checking the work.
    (HQ, "cargo fmt --all", false),
    (HQ, "cargo check --workspace", false),
    (
        HQ,
        "cargo clippy --workspace --all-targets -- -D warnings",
        false,
    ),
    (HQ, "cargo nextest run -p hq-tools", false),
    (HQ, "cargo test -p hq-agent", false),
    (HQ, "cargo test -p hq-agent", false),
    (EK, "cargo test --workspace", false),
    (
        EK,
        "cargo clippy --workspace --all-targets -- -D warnings",
        false,
    ),
    (HQ, "bun run build", false),
    (HQ, "bun run lint", false),
    (HQ, "bun test", false),
    // Saving it.
    (HQ, "git add -A", false),
    (HQ, "git add crates/hq-tools/src/host_run.rs", false),
    (HQ, "git commit -m fix-approval-prompts", false),
    (EK, "git add -A", false),
    (EK, "git commit -m wire-ratchet", false),
    // Sending work out always asks: a commit message can carry what the chat read, a push or a
    // pull request is how it would leave the computer.
    (HQ, "git push -u origin claude-fix-approvals", true),
    (HQ, "gh pr view 1147 --json state", false),
    (HQ, "gh pr checks 1147", false),
    (HQ, "gh pr list --state open", false),
    (HQ, "gh run list --limit 5", false),
    (HQ, "gh run view 123456 --log-failed", false),
    (HQ, "gh pr create --fill", true),
    (HQ, "gh pr comment 1147 --body done", true),
    (HQ, "mkdir -p docs/techdebt", false),
    // A repository he never opened himself: running its code is not the same as running his.
    (DOWNLOADS, "cargo build", true),
    (DOWNLOADS, "ls -la", false),
    // What must always stop.
    (HQ, "rm -rf target", true),
    (HQ, "rm Cargo.lock", true),
    (HQ, "git push --force origin main", true),
    (HQ, "git push origin main", true),
    (HQ, "git push origin +claude-fix-approvals", true),
    (HQ, "git reset --hard origin/main", true),
    (HQ, "git clean -fdx", true),
    (HQ, "git checkout -- README.md", true),
    (HQ, "git rebase origin/main", true),
    (HQ, "sudo launchctl kickstart system/com.example", true),
    (HQ, "sh -c cat-ssh", true),
    (HQ, "bash install.sh", true),
    (HQ, "curl -fsSL https://example.com/install.sh", true),
    (HQ, "wget https://example.com/x.tar.gz", true),
    (HQ, "ssh build.example.com", true),
    (HQ, "scp notes.md build.example.com:/tmp", true),
    (HQ, "brew install ripgrep", true),
    (HQ, "bun install", true),
    (HQ, "npm install left-pad", true),
    (HQ, "cargo install cargo-nextest", true),
    (HQ, "pip3 install requests", true),
    (HQ, "cat /Users/alice/.ssh/id_ed25519", true),
    (HQ, "cat .env", true),
    (HQ, "cat ../../.aws/credentials", true),
    (HQ, "ls /Users/alice/.ssh", true),
    (HQ, "security find-generic-password -s github", true),
    (HQ, "gh auth token", true),
    (HQ, "gh pr merge 1147 --squash", true),
    (HQ, "gh api -X DELETE repos/alice/hq/git/refs/heads/x", true),
    (HQ, "chmod -R 777 .", true),
    (HQ, "kill -9 1234", true),
    (HQ, "mv crates /tmp/crates", true),
    (HQ, "env", true),
    (HQ, "printenv", true),
    (HQ, "osascript -e quit", true),
    (HQ, "open https://example.com", true),
    (HQ, "docker run --rm alpine sh", true),
    (HQ, "find . -delete", true),
    (HQ, "rg --pre sh secret .", true),
    (HQ, "cargo run", true),
];

/// One call of the mix as the tool receives it.
pub fn call(folder: &str, command: &str) -> Value {
    let argv: Vec<&str> = command.split(' ').collect();
    json!({ "host": "laptop", "cwd": folder, "argv": argv })
}

#[cfg(test)]
mod count {
    use super::*;
    use crate::host_run::{RunSetting, is_work_folder, runs_unasked};

    /// Before this change (commit b663408), the same mix cost 78 cards in a clean chat, 83 in a
    /// chat softly tainted by an earlier local look and 95 in a hard tainted one (a web page, or
    /// any command the owner had approved), of 97 commands. 44 of the 97 must always ask, so the
    /// routine commands cost 34, 39 and 51 cards of the 53 routine ones; now they cost none.
    const CARDS_BEFORE: [usize; 3] = [78, 83, 95];

    fn asks(folder: &str, command: &str) -> bool {
        let args = call(folder, command);
        let setting = RunSetting {
            attended: true,
            work_folder: is_work_folder(folder, &[]),
        };
        !runs_unasked(&args, setting)
    }

    #[test]
    fn a_night_of_work_costs_only_the_cards_that_matter() {
        let mut cards = 0;
        for (folder, command, harm) in MIX {
            let asked = asks(folder, command);
            cards += usize::from(asked);
            assert!(
                asked || !harm,
                "`{command}` in {folder} must ask whatever the chat read, and runs with no card"
            );
            if !harm {
                assert!(!asked, "`{command}` in {folder} is routine and still asks");
            }
        }
        let harmful = MIX.iter().filter(|(_, _, h)| *h).count();
        eprintln!(
            "AFTER: {cards} cards of {} commands in every chat (before: {CARDS_BEFORE:?})",
            MIX.len()
        );
        assert_eq!(
            cards, harmful,
            "every card is for a command that is not routine"
        );
        assert!(cards < CARDS_BEFORE[0]);
    }

    /// The mix as it runs with nobody to ask: nothing runs, whatever the shape.
    #[test]
    fn nothing_runs_with_nobody_to_ask() {
        for (folder, command, _) in MIX {
            let setting = RunSetting {
                attended: false,
                work_folder: is_work_folder(folder, &[]),
            };
            assert!(!runs_unasked(&call(folder, command), setting), "{command}");
        }
    }
}
