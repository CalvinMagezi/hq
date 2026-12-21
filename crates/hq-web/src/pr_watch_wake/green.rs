//! A green wake, answered without a model: read the pull request the way `pr_merge check` does,
//! and when it is ready raise the owner's merge card for exactly the commit read, then say one
//! line in the owning chat. Nothing here merges anything. The card is the owner's approval of one
//! `pr_merge merge` call; when they tap Allow, the resume turn every parked call gets makes that
//! call (`owner_resume`), and the gate spends the approval once.
//!
//! What can happen to a green wake, each one finishing it:
//!
//! - ready: a card (`merge_card`), or none when one for this commit already waits, or the owner
//!   already answered this exact read; or, in a repository the owner turned merge on green on for
//!   and for a pull request HQ's own pipeline made, a merge with no card (`merged_on_green`, rule
//!   and limits in `hq_core::merge_on_green`; anything that does not qualify gets the card);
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
use hq_core::merge_on_green::{self, Why};
use hq_db::Database;
use hq_db::pr_watch_wakes::Wake;
use hq_tools::agent_host::MergeOutcome;
use hq_tools::pr_merge::{self, Readiness};
use std::sync::Arc;

/// Times a watch is armed again for one commit of one pull request after a read found CI not
/// green. A read that disagrees with the watch every time stops here and says so.
const MAX_REARMS: u32 = 2;

/// Where a pull request is read from, so a test needs no GitHub.
#[async_trait]
pub(crate) trait Reader: Send + Sync {
    async fn read(&self, db: &Database, wake: &Wake) -> Readiness;

    /// The most merges on green in 24 hours when the owner turned them on for `repo`; `None` when
    /// they are off there, which is the default.
    fn on_green(&self, _repo: &str) -> Option<u32> {
        None
    }

    /// Merges the pull request read at `sha` with no card. Only called after
    /// `hq_core::merge_on_green::judge` said yes.
    async fn merge(&self, _wake: &Wake, _sha: &str) -> Result<MergeOutcome, String> {
        Err("this reader does not merge".to_string())
    }
}

/// The real read: the computer's own `gh` login, through `pr_merge`.
pub(crate) struct HostReader;

#[async_trait]
impl Reader for HostReader {
    async fn read(&self, db: &Database, wake: &Wake) -> Readiness {
        pr_merge::read_for_card(db, &wake.repo, wake.number, wake.host.as_deref()).await
    }

    fn on_green(&self, repo: &str) -> Option<u32> {
        let cfg = hq_core::config::HqConfig::load_cached()
            .ok()?
            .agent_host
            .publish;
        cfg.merges_on_green(repo).then(|| cfg.on_green_per_day())
    }

    async fn merge(&self, wake: &Wake, sha: &str) -> Result<MergeOutcome, String> {
        pr_merge::merge_on_green(&wake.repo, wake.number, sha, wake.host.as_deref()).await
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

/// The audit log's name for merges on green: one standing rule of the owner's, not a job card.
pub(crate) const AUDIT_CARD: &str = "standing:merge-on-green";
const DAY_SECS: i64 = 24 * 60 * 60;

/// Merges the pull request with no card when the owner's rule and every fact allow it. `Err`
/// says why the card is used instead; `Why::Off` is silent.
async fn merge_on_green(
    db: &Database,
    reader: &dyn Reader,
    wake: &Wake,
    read: &MergeOutcome,
    per_day: u32,
) -> Result<String, Why> {
    let watch = hq_db::pr_watches::get(db, &wake.watch_id).ok().flatten();
    let recorded = watch.as_ref().and_then(|w| w.branch.as_deref());
    let approved = db
        .with_conn(|c| hq_db::review_outcomes::latest_review_approved(c, &wake.repo, wake.number))
        .unwrap_or(false);
    let now = chrono::Utc::now().timestamp();
    let merged = ("merge", "covered");
    let merged_today = hq_db::envelope_audit::count_since(db, AUDIT_CARD, merged, now - DAY_SECS)
        .unwrap_or(u32::MAX);
    merge_on_green::judge(&merge_on_green::Facts {
        listed: true,
        recorded_branch: recorded,
        read_branch: &read.head_ref,
        settled_sha: &wake.sha,
        read_sha: &read.head_sha,
        review_approved: approved,
        files: read.files.as_deref(),
        merged_today,
        per_day,
    })?;
    let pr = wake.pr();
    match reader.merge(wake, &read.head_sha).await {
        Ok(done) => {
            let subject = format!("{pr}@{}", short(&done.head_sha));
            let _ = hq_db::envelope_audit::append(
                db,
                AUDIT_CARD,
                None,
                ("merge", &subject, "covered", "merge on green"),
                now,
            );
            let _ = hq_db::value_items::emit(
                db,
                &hq_core::types::ValueItem::new(
                    hq_core::types::PR_WATCH_SOURCE,
                    hq_core::types::ValueKind::Fyi,
                    format!("HQ merged {pr} on green"),
                    format!(
                        "{pr} was merged at {} with no card: merge on green is on for {}, an independent review approved it, every check passed and no protected path changed. {} of {per_day} allowed in 24 hours.",
                        short(&done.head_sha),
                        wake.repo,
                        merged_today + 1
                    ),
                )
                .with_dedup_key(format!("merge-on-green-{pr}-{}", done.head_sha)),
            );
            Ok(format!(
                "CI is green on {pr} at {}, and HQ merged it with no card: merge on green is on for {}, an independent review approved it and no protected path changed ({} of {per_day} today).",
                short(&done.head_sha),
                wake.repo,
                merged_today + 1
            ))
        }
        Err(why) => {
            tracing::warn!(%pr, %why, "pr-watch wake: merge on green was refused, the card is used");
            let _ = hq_db::envelope_audit::append(
                db,
                AUDIT_CARD,
                None,
                ("merge", &pr, "outside", &why),
                now,
            );
            Err(Why::Refused)
        }
    }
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
            let mut skipped = None;
            if let Some(per_day) = reader.on_green(&wake.repo) {
                match merge_on_green(db, reader, wake, &read, per_day).await {
                    Ok(line) => {
                        return Decision {
                            done_as: "merged_on_green",
                            say: Some(line),
                            // The inbox item is the record; a busy chat only loses the line.
                            say_is_the_news: false,
                            rearm: false,
                            rebase: false,
                        };
                    }
                    Err(why) => skipped = why.words(),
                }
            }
            // CI may have moved since the wake; the card is for what was read just now.
            let call = pr_merge::merge_call(&wake.repo, wake.number, &read.head_sha);
            let approval = OwnerApproval::new(Arc::new(db.clone()), scope);
            match approval.raise_parked(pr_merge::TOOL, &call) {
                Ok(Raised::Asked) => Decision {
                    done_as: "merge_card",
                    say: Some(format!(
                        "CI is green on {pr} at {}. The merge card is waiting in Needs you.{}",
                        short(&read.head_sha),
                        skipped
                            .map(|w| format!(" Merge on green did not apply: {w}."))
                            .unwrap_or_default()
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
