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

/// Why there is no scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Missing {
    /// Nothing the owner granted covers the work.
    NotCovered,
    /// The computer did not say which repository the folder is: out of reach, or no GitHub origin.
    Unreadable,
}

/// The scope of the work `row` did, or `None` when nothing the owner granted covers it. `None`
/// leaves the wake to the ordinary driver flow, which tells the chat: it is never a silent drop.
pub(super) async fn resolve(
    ctx: &Ctx<'_>,
    row: &HarnessSessionRow,
    checkout: Option<&session_checkouts::Checkout>,
) -> Option<Scope> {
    find(ctx, row, checkout).await.ok()
}

/// [`resolve`], saying which of the two it is when there is none.
pub(super) async fn find(
    ctx: &Ctx<'_>,
    row: &HarnessSessionRow,
    checkout: Option<&session_checkouts::Checkout>,
) -> Result<Scope, Missing> {
    if let Some(card) = card_for(ctx.db, ctx.thread, ctx.now) {
        return Ok(Scope::from_card(&card));
    }
    let checkout = checkout.ok_or(Missing::NotCovered)?;
    let branch = checkout
        .branch
        .clone()
        .filter(|b| hq_agent::governance::is_hq_branch(b))
        .ok_or(Missing::NotCovered)?;
    let folder = checkout.folder.trim();
    if folder.is_empty() {
        return Err(Missing::NotCovered);
    }
    // The host says which repository this is: the owner's grant names a repository, and a
    // checkout's own record names only a folder.
    let repo = ctx
        .ops
        .origin_repo(&row.host, folder)
        .await
        .ok_or(Missing::Unreadable)?;
    if !granted(ctx, &repo, &branch) {
        return Err(Missing::NotCovered);
    }
    Ok(Scope {
        host: row.host.clone(),
        folder: folder.to_string(),
        branch,
        card: None,
    })
}

/// The scope for a pull request already open on `repo`'s `branch`: the same grants as
/// [`resolve`], and the computer must itself say its folder is `repo` (a branch name is not unique
/// across repositories), and the card, if one is used, must be for this very branch.
pub(super) async fn resolve_pr(
    ctx: &Ctx<'_>,
    row: &HarnessSessionRow,
    checkout: &session_checkouts::Checkout,
    (repo, branch): (&str, &str),
) -> Option<Scope> {
    if let Some(card) = card_for(ctx.db, ctx.thread, ctx.now)
        && card.branch == branch
        && card.repo.eq_ignore_ascii_case(repo)
    {
        return Some(Scope::from_card(&card));
    }
    if checkout.branch.as_deref() != Some(branch) {
        return None;
    }
    let folder = checkout.folder.trim();
    if folder.is_empty() {
        return None;
    }
    let origin = ctx.ops.origin_repo(&row.host, folder).await?;
    (origin.eq_ignore_ascii_case(repo)
        && (granted(ctx, &origin, branch) || chartered(ctx, &row.host, &origin, branch)))
    .then(|| Scope {
        host: row.host.clone(),
        folder: folder.to_string(),
        branch: branch.to_string(),
        card: None,
    })
}

/// Whether the chat's charter covers CI and lane work (a CI fix, a rebase) on `branch` of `repo`
/// on `host` (`docs/security/CHARTERS.md`, row 10): an `hq/` branch of a charter repository, on one
/// of its computers. Each answer is logged against the charter. Used only for a pull request that
/// is already open: a charter is no grant for starting a task's builder through the pipeline.
fn chartered(ctx: &Ctx<'_>, host: &str, repo: &str, branch: &str) -> bool {
    use hq_core::charter::{Act, Class, Target};
    let scope = format!("web:{}", ctx.thread);
    let Ok(Some(row)) = hq_db::charters::active_for_scope(ctx.db, &scope, ctx.now) else {
        return false;
    };
    let Ok(charter) = row.charter() else {
        return false;
    };
    let act = Act::work(
        Class::CiAndLane,
        Target {
            host: Some(host),
            repo: Some(repo),
            branch: Some(branch),
            ..Target::default()
        },
    );
    let verdict = charter.covers(&act, &row.state(ctx.now));
    let _ = hq_db::charters::append(
        ctx.db,
        &row.id,
        (
            Class::CiAndLane.as_str(),
            "pipeline_ci_fix",
            &format!("{repo} {branch}"),
            verdict.verdict(),
            verdict.why(),
        ),
        ctx.now,
    );
    verdict.is_covered()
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
