//! A green wake, answered without a model: read the pull request the way `pr_merge check` does,
//! and when it is ready raise the owner's merge card for exactly the commit read, then say one
//! line in the owning chat. Nothing here merges anything. The card is the owner's approval of one
//! `pr_merge merge` call; when they tap Allow, the resume turn every parked call gets makes that
//! call (`owner_resume`), and the gate spends the approval once.
//!
//! What can happen to a green wake, each one finishing it:
//!
//! - ready: a card (`merge_card`), or none when one for this commit already waits, or the owner
//!   already answered this exact read;
//! - merged or closed in the meantime: nothing to ask (`closed`);
//! - CI is not green any more (a new commit, a re-run) or GitHub has not worked out mergeability:
//!   the watch is armed again on that one pull request (`rearmed`), at most twice per commit, so
//!   the next settle decides and nothing loops;
//! - a rule refuses it (draft, conflict, fork, wrong base, protected branch, merge commit, a
//!   `never_merge` repository) or no computer could read it: one plain notice (`blocked`), worded
//!   here, never with a title, branch or check name from the pull request.
//!
//! Text from GitHub (titles, branch names, check names) reaches the owner only on the approval
//! card, which bounds and quotes it as data; the chat line carries the repository, the number and
//! a short commit.

use async_trait::async_trait;
use hq_agent::governance::{OwnerApproval, Raised, owner_approval_prefix};
use hq_core::merge_check::Block;
use hq_db::Database;
use hq_db::pr_watch_wakes::Wake;
use hq_tools::pr_merge::{self, Readiness};
use std::sync::Arc;

/// Times a watch is armed again for one commit of one pull request after a read found CI not
/// green. A read that disagrees with the watch every time stops here and says so.
const MAX_REARMS: u32 = 2;

/// Where a pull request is read from, so a test needs no GitHub.
#[async_trait]
pub(crate) trait Reader: Send + Sync {
    async fn read(&self, db: &Database, wake: &Wake) -> Readiness;
}

/// The real read: the computer's own `gh` login, through `pr_merge`.
pub(crate) struct HostReader;

#[async_trait]
impl Reader for HostReader {
    async fn read(&self, db: &Database, wake: &Wake) -> Readiness {
        pr_merge::read_for_card(db, &wake.repo, wake.number, wake.host.as_deref()).await
    }
}

/// What to do about a green wake, once decided.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Decision {
    /// How the wake is recorded as finished.
    pub(crate) done_as: &'static str,
    /// The one line for the chat, if any.
    pub(crate) say: Option<String>,
    /// The line is the only thing the owner gets, so a busy chat holds the wake back and a later
    /// pass says it. A line beside a card is best effort.
    pub(crate) say_is_the_news: bool,
    /// Watch this pull request again.
    pub(crate) rearm: bool,
    /// The pull request cannot merge for a conflict: HQ may rebase it once before it says so.
    pub(crate) rebase: bool,
}

impl Decision {
    fn quiet(done_as: &'static str) -> Self {
        Self {
            done_as,
            say: None,
            say_is_the_news: false,
            rearm: false,
            rebase: false,
        }
    }

    fn notice(text: String) -> Self {
        Self {
            done_as: "blocked",
            say: Some(text),
            say_is_the_news: true,
            rearm: false,
            rebase: false,
        }
    }
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// Whether a card for this pull request at this commit already waits in the chat.
fn card_waits(db: &Database, scope: &str, wake: &Wake, sha: &str) -> bool {
    hq_db::owner_approvals::waiting_calls(db, &owner_approval_prefix(scope), pr_merge::TOOL)
        .unwrap_or_default()
        .iter()
        .any(|(_, args)| pr_merge::is_merge_of(args, &wake.repo, wake.number, sha))
}

pub(crate) async fn decide(
    db: &Database,
    reader: &dyn Reader,
    wake: &Wake,
    thread: &str,
) -> Decision {
    let pr = wake.pr();
    let scope = format!("web:{thread}");
    // A card for this commit already waits: nothing to read and nothing to add. Reading again
    // would replace the facts that card is bound to.
    if card_waits(db, &scope, wake, &wake.sha) {
        return Decision::quiet("merge_card");
    }
    match reader.read(db, wake).await {
        Readiness::Ready(read) => {
            // CI may have moved since the wake; the card is for what was read just now.
            let call = pr_merge::merge_call(&wake.repo, wake.number, &read.head_sha);
            let approval = OwnerApproval::new(Arc::new(db.clone()), scope);
            match approval.raise_parked(pr_merge::TOOL, &call) {
                Ok(Raised::Asked) => Decision {
                    done_as: "merge_card",
                    say: Some(format!(
                        "CI is green on {pr} at {}. The merge card is waiting in Needs you.",
                        short(&read.head_sha)
                    )),
                    say_is_the_news: false,
                    rearm: false,
                    rebase: false,
                },
                Ok(Raised::Waiting | Raised::Answered) => Decision::quiet("merge_card"),
                Err(why) => {
                    tracing::warn!(%pr, %why, "pr-watch wake: no merge card was raised");
                    Decision::notice(format!(
                        "CI is green on {pr}, but HQ could not put its merge card in front of you: {why}"
                    ))
                }
            }
        }
        Readiness::NeverMerge => Decision::notice(format!(
            "CI is green on {pr}. HQ never merges in {}, by your own rule, so there is no card: the merge is yours.",
            wake.repo
        )),
        Readiness::NoHost(why) => {
            tracing::warn!(%pr, %why, "pr-watch wake: could not read the pull request");
            Decision::notice(format!(
                "CI is green on {pr}, but HQ could not reach a computer to read it, so there is no merge card. Ask me to check it once a computer is connected."
            ))
        }
        Readiness::Blocked { block, reason } => {
            tracing::info!(%pr, ?block, %reason, "pr-watch wake: not ready to merge");
            match block {
                Block::NotOpen => Decision::quiet("closed"),
                Block::NotGreen | Block::Computing => rearm_or_say(db, wake, &pr),
                Block::Draft => Decision::notice(format!(
                    "CI is green on {pr}, but it is still a draft, so HQ did not make a merge card. Mark it ready for review and ask me to check it."
                )),
                Block::Conflict => Decision {
                    rebase: true,
                    ..Decision::notice(format!(
                        "CI is green on {pr}, but it has a merge conflict, so it cannot be merged as it is and HQ did not make a merge card. The branch needs updating first."
                    ))
                },
                other => Decision::notice(format!(
                    "CI is green on {pr}, but HQ's merge rules refuse it: {}. There is no merge card.",
                    refusal_words(other)
                )),
            }
        }
    }
}

fn refusal_words(block: Block) -> &'static str {
    match block {
        Block::Fork => "it comes from a fork, and HQ merges only branches of the repository itself",
        Block::WrongBase => {
            "it does not target the default branch, which only a computer whose HQ host is out of date still refuses: update the host (host_update) and ask me to merge it"
        }
        Block::Protected => {
            "its branch is a long-lived one, which only a computer whose HQ host is out of date still refuses: update the host (host_update) and ask me to merge it"
        }
        Block::MergeCommit => "its branch holds a merge commit and needs a rebase first",
        _ => "ask me and I will read which rule",
    }
}

/// CI is not green on the live read: watch again so the next settle decides, up to the cap.
fn rearm_or_say(db: &Database, wake: &Wake, pr: &str) -> Decision {
    let key = format!("green-recheck:{}#{}:{}", wake.repo, wake.number, wake.sha);
    let now = chrono::Utc::now().timestamp();
    match hq_db::auto_fix_rounds::try_claim_round(db, &key, MAX_REARMS, now) {
        Ok(Ok(_)) => Decision {
            done_as: "rearmed",
            say: None,
            say_is_the_news: false,
            rearm: true,
            rebase: false,
        },
        _ => Decision::notice(format!(
            "CI looked green on {pr}, but the live read keeps saying otherwise, so HQ stopped watching it and made no merge card. Ask me to check it."
        )),
    }
}

#[cfg(test)]
#[path = "green_tests.rs"]
mod tests;
