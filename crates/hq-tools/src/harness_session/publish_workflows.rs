//! Workflow files in a helper's push: HQ carries them only after the owner read the change on a
//! card and said yes, once for each commit. A workflow runs with the repository's secrets as soon
//! as it is pushed, so no job card, charter, standing rule or earlier yes stands in for this one.

use super::*;
use crate::agent_host::PublishOutcome;
use hq_core::publish_check::PUBLISH_WORKFLOWS_CALL;
use hq_core::types::{ValueItem, ValueKind};
use hq_db::approval_requests::{self, HeldCall};
use hq_db::{owner_approvals, value_items};
use value_items::RequestState;

const SOURCE: &str = "session-publish";
/// Every card here is `publish-workflows:<repo>:<branch>:<commit>`.
pub const KEY_PREFIX: &str = "publish-workflows:";
const CARD_DAYS: i64 = 3;
const TRY_EVENT: &str = "publish_workflows_try";
/// How long before a push the owner allowed is tried again, and how often in all.
const RETRY_SECS: i64 = 600;
const MAX_TRIES: i64 = 6;

/// What HQ would call to publish again once the owner has said yes.
pub(super) struct Asker<'a> {
    pub session: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub replace: Option<&'a str>,
    pub team: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Gate {
    Allowed,
    Pending,
    Declined,
}

/// Whether the refusal is one a workflow file caused, so asking again with them carried can help.
pub(super) fn refused_for_workflows(error: &anyhow::Error) -> bool {
    let said = error.to_string();
    said.contains(".github/workflows/") && said.contains("never published")
}

fn key(repo: &str, branch: &str, head: &str) -> String {
    format!("{KEY_PREFIX}{}:{branch}:{head}", repo.to_ascii_lowercase())
}

/// Whether this exact commit already went up for this session, to this branch: under another
/// branch name the same commit could start a workflow the owner was not asked about.
fn pushed_before(db: &Database, session: &str, plan: &PublishOutcome) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM harness_session_events
             WHERE session_id = ?1 AND kind = ?2 AND json_extract(detail, '$.head') = ?3
               AND json_extract(detail, '$.branch') = ?4
               AND lower(json_extract(detail, '$.repo')) = lower(?5))",
            rusqlite::params![
                session,
                super::publish::EVENT_KIND,
                plan.head,
                plan.branch,
                plan.repo
            ],
            |r| r.get(0),
        )?)
    })
}

/// Whether a card for a later commit of the same branch is now waiting.
fn replaced_by_a_newer_card(db: &Database, key: &str) -> Result<bool> {
    let Some((branch_prefix, _)) = key.rsplit_once(':') else {
        return Ok(false);
    };
    let waiting =
        owner_approvals::waiting_calls(db, &format!("{branch_prefix}:"), PUBLISH_WORKFLOWS_CALL)?;
    Ok(!waiting.is_empty())
}

/// A signed yes that is still good, on a card HQ wrote with the change on it.
fn approved(db: &Database, key: &str) -> Result<bool> {
    if !(value_items::is_signed_approval(db, key)?
        && super::folder_request::approval_unspent(db, key)?)
    {
        return Ok(false);
    }
    let Some((id, _)) = value_items::latest_item_by_dedup(db, key)? else {
        return Ok(false);
    };
    Ok(owner_approvals::call_of(db, &id)?.is_some_and(|(tool, ..)| tool == PUBLISH_WORKFLOWS_CALL))
}

/// The owner's answer for this commit, filing the card when there is none.
pub(super) fn gate(db: &Database, plan: &PublishOutcome, asker: &Asker<'_>) -> Result<Gate> {
    if plan.head.is_empty() {
        bail!("publish refused (refused): the computer did not name the commit to approve");
    }
    if pushed_before(db, asker.session, plan)? {
        return Ok(Gate::Allowed);
    }
    let key = key(&plan.repo, &plan.branch, &plan.head);
    if approved(db, &key)? {
        return Ok(Gate::Allowed);
    }
    let latest = value_items::latest_engagement_by_dedup(db, &key)?;
    match RequestState::from_latest(latest, chrono::Utc::now()) {
        RequestState::Declined => return Ok(Gate::Declined),
        RequestState::Wait => return Ok(Gate::Pending),
        RequestState::Ask => {}
    }
    // A card for an older commit of this branch can no longer push anything.
    let older = format!(
        "{KEY_PREFIX}{}:{}:",
        plan.repo.to_ascii_lowercase(),
        plan.branch
    );
    for (id, _) in owner_approvals::waiting_calls(db, &older, PUBLISH_WORKFLOWS_CALL)? {
        value_items::retire(db, &id)?;
    }
    let names: Vec<&str> = plan.workflows.iter().map(|w| w.path.as_str()).collect();
    let mut item = ValueItem::new(
        SOURCE,
        ValueKind::ActionNeeded,
        format!("Push a workflow change to {}?", plan.repo),
        format!(
            "A helper's branch changes {}. A workflow runs on GitHub with the repository's secrets \
             as soon as it is pushed, so read each change first. Allow pushes this commit and \
             opens the pull request. If the branch gets another commit and still changes a \
             workflow, you are asked again. Dismiss to refuse.",
            names.join(", ")
        ),
    )
    .with_dedup_key(key);
    item.expires_at = Some(chrono::Utc::now() + chrono::Duration::days(CARD_DAYS));
    let changes: Vec<Value> = plan
        .workflows
        .iter()
        .map(|w| json!({ "file": w.path, "patch": w.diff }))
        .collect();
    let args = json!({
        "repository": plan.repo,
        "branch": plan.branch,
        "commit": plan.head,
        "other_files": plan.files.saturating_sub(plan.workflows.len()),
        "changes": changes,
        "title": asker.title,
        "description": asker.body,
        "session": asker.session,
        "replace": asker.replace,
        "team": asker.team,
    });
    approval_requests::file_call(
        db,
        &item,
        &HeldCall {
            tool: PUBLISH_WORKFLOWS_CALL,
            args: &args,
            why: owner_approvals::Why::Policy,
            tainted: false,
            taint_source: None,
        },
    )?;
    Ok(Gate::Pending)
}

pub(super) fn pending(repo: &str) -> Value {
    json!({
        "status": "pending_owner_approval",
        "repo": repo,
        "message": "Nothing was pushed yet: this branch changes a workflow file, so the owner has a \
                    card showing the change. HQ pushes and opens the pull request itself when they \
                    say yes. You do not need to wait or call again.",
    })
}

/// Pushes what the owner said yes to, so the yes needs nobody to call again. Run by the sweep.
pub async fn apply_owner_answers(db: Arc<Database>) -> Result<()> {
    let cfg = super::agent_host_config().publish;
    apply_with(&db, &cfg, |name| agent_host::host(Some(name))).await
}

pub(super) async fn apply_with(
    db: &Arc<Database>,
    cfg: &hq_core::config::PublishConfig,
    host: impl Fn(&str) -> Result<Host>,
) -> Result<()> {
    // The timer and the host event loop both sweep; two passes at once would push twice.
    static APPLYING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let Ok(_only_pass) = APPLYING.try_lock() else {
        return Ok(());
    };
    for (args, key) in owner_approvals::approved_calls(db, KEY_PREFIX, PUBLISH_WORKFLOWS_CALL)? {
        if !approved(db, &key)? {
            continue;
        }
        let text = |name: &str| args[name].as_str().unwrap_or_default().to_string();
        let (session, repo) = (text("session"), text("repository"));
        let (tries, recent) = tries(db, &session, &key)?;
        if tries >= MAX_TRIES || recent {
            continue;
        }
        db.with_conn(|c| registry::record_event(c, &session, TRY_EVENT, &key, None))?;
        let replace = args["replace"].as_str().map(str::to_string);
        let done = super::publish::publish_with(
            db,
            cfg,
            &session,
            (&text("title"), &text("description")),
            replace.as_deref(),
            args["team"].as_bool().unwrap_or(false),
            &host,
        )
        .await;
        match done {
            Ok(v) if v["status"] == "published" => {
                value_items::consume_approval(db, &key)?;
                say(
                    db,
                    &format!("{key}:pushed"),
                    &format!("Pushed the workflow change to {repo}"),
                    v["url"].as_str().unwrap_or_default(),
                )?;
            }
            // The branch moved on: a new card is up for the new commit, and this yes is for the old.
            Ok(v)
                if v["status"] == "pending_owner_approval"
                    && replaced_by_a_newer_card(db, &key)? =>
            {
                value_items::consume_approval(db, &key)?;
            }
            other => {
                let why = match other {
                    Ok(v) => v["message"]
                        .as_str()
                        .unwrap_or("it was held back")
                        .to_string(),
                    Err(e) => e.to_string(),
                };
                if tries == 0 {
                    say(
                        db,
                        &format!("{key}:failed"),
                        &format!("Your yes for {repo} is kept, but the push has not gone through"),
                        &format!("{why}\n\nHQ tries again every few minutes for about an hour."),
                    )?;
                }
            }
        }
    }
    Ok(())
}

/// How often this push was tried, and whether one try is too fresh to repeat.
fn tries(db: &Database, session: &str, key: &str) -> Result<(i64, bool)> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*), COALESCE(SUM(created_at > datetime('now', ?4)), 0)
             FROM harness_session_events WHERE session_id = ?1 AND kind = ?2 AND actor = ?3",
            rusqlite::params![session, TRY_EVENT, key, format!("-{RETRY_SECS} seconds")],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? > 0)),
        )?)
    })
}

fn say(db: &Database, dedup: &str, title: &str, body: &str) -> Result<()> {
    let item = ValueItem::new(SOURCE, ValueKind::Fyi, title.to_string(), body.to_string())
        .with_dedup_key(dedup.to_string());
    value_items::emit(db, &item)
}

#[cfg(test)]
mod tests;
