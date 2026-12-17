//! Where a pipeline step runs and whether the pipeline may act there: one computer, one
//! repository folder, one `hq/*` branch. A job card names them. Without a card, a driven builder
//! on an `hq/*` branch of a repository the owner granted (a standing repository rule, or
//! `github_write.repos`) has the same scope, found from the builder's own checkout. The card
//! stays the stronger thing: it alone lets the pipeline start more tasks by itself.

use super::*;

/// What a step needs to know about where the work is.
#[derive(Debug, Clone)]
pub(super) struct Scope {
    /// The computer the builder ran on, which a review, a fix and the PR watch go back to.
    pub host: String,
    /// The repository's folder on that computer.
    pub folder: String,
    /// The `hq/*` branch the builder works on.
    pub branch: String,
    /// The card this scope came from, if it came from one.
    pub card: Option<CardRow>,
}

impl Scope {
    pub(super) fn from_card(card: &CardRow) -> Self {
        Self {
            host: card.host.clone(),
            folder: card.folder.clone(),
            branch: card.branch.clone(),
            card: Some(card.clone()),
        }
    }
}

/// The scope of the work `row` did, or `None` when nothing the owner granted covers it. `None`
/// leaves the wake to the ordinary driver flow, which tells the chat: it is never a silent drop.
pub(super) async fn resolve(
    ctx: &Ctx<'_>,
    row: &HarnessSessionRow,
    checkout: Option<&session_checkouts::Checkout>,
) -> Option<Scope> {
    if let Some(card) = card_for(ctx.db, ctx.thread, ctx.now) {
        return Some(Scope::from_card(&card));
    }
    let checkout = checkout?;
    let branch = checkout
        .branch
        .clone()
        .filter(|b| hq_agent::governance::is_hq_branch(b))?;
    let folder = checkout.folder.trim();
    if folder.is_empty() {
        return None;
    }
    // The host says which repository this is: the owner's grant names a repository, and a
    // checkout's own record names only a folder.
    let repo = ctx.ops.origin_repo(&row.host, folder).await?;
    granted(ctx, &repo, &branch).then(|| Scope {
        host: row.host.clone(),
        folder: folder.to_string(),
        branch,
        card: None,
    })
}

/// Whether the owner allowed automated work on `branch` of `repo`: listed for HQ's writes, or
/// covered by a standing repository rule.
fn granted(ctx: &Ctx<'_>, repo: &str, branch: &str) -> bool {
    ctx.allowed_repos
        .iter()
        .any(|r| r.trim().eq_ignore_ascii_case(repo))
        || hq_tools::harness_session::job_card::covers_repo_or_grant(
            ctx.db,
            Some(&format!("web:{}", ctx.thread)),
            repo,
            Some(branch),
            ctx.now,
        )
}
