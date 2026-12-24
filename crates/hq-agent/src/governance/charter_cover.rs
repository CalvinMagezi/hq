//! The chat's charter, as the approval layer reads it (`docs/security/CHARTERS.md`).
//!
//! A charter strips the per-step ask inside its scope and nothing else. This is the one place that
//! asks it: `owner_decision` calls [`OwnerApproval::charter_cover`] for a call that would ask, and
//! only for one no rule of its own already forces to a card (`always_ask`, a tainted-chat ask, a
//! push the outbound check held back). The decision itself is `hq_core::charter::Charter::covers`,
//! over an `Act` built by `hq_tools::charter::classify`; the floor (merge, money, sending as the
//! owner, deleting outside a worktree, HQ itself, credentials, the phone) is checked first there
//! and cannot be covered by a charter or by a grant answered "for this charter".
//!
//! Once the chat has read outside text, files, shell and publishing are no longer covered (the
//! same rule a folder allow has): text from a web page can pick a file or a branch. Builds, tasks,
//! watches and messages to the chat's own helpers stay covered, as a command allow does, because
//! what they can do is bounded by their shapes. Walk-away alone ignores this rule: the owner chose
//! that nothing ask while it is on, so a read of outside text no longer ends its cover.

use std::path::PathBuf;

use hq_core::charter::Class;
use hq_core::envelope::Cover;
use hq_tools::host_run::repo_facts::{self, RepoFacts};
use hq_tools::host_run::{outbound, rule, walk_away};
use serde_json::Value;

use super::OwnerApproval;
use super::folder_scope;
use super::governed_tool::GovernedTool;
use super::tainted_calls::{host_probe_asks, tainted_reason_for};

/// A call a charter covers: what the gate must do before the call runs, and what to count.
#[derive(Debug, Clone, PartialEq)]
pub struct CharterCover {
    pub charter_id: String,
    pub class: String,
    /// A shell command runs with its sandbox confined to these folders.
    pub confine: Option<Vec<PathBuf>>,
    /// A `host_run` call: the gate marks it as it does for an approval.
    pub host_run: bool,
}

fn working_dir() -> Option<String> {
    std::env::current_dir()
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

impl OwnerApproval {
    /// When the owner's walk-away ends, while one is on. A store that cannot be read says none.
    pub fn walking_away(&self) -> Option<i64> {
        hq_db::charters::walk_away_now(&self.db, chrono::Utc::now().timestamp())
            .inspect_err(|e| tracing::warn!(%e, "owner approval: reading the walk-away failed"))
            .ok()
            .flatten()
            .map(|row| row.ends_at)
    }

    /// Whether the chat's charter covers `tool` with `args`, so it runs with no card. Everything
    /// that is not covered, floor or outside the scope, asks as it always did. A store that cannot
    /// be read covers nothing. Every covered call, and every call left to the owner, is logged.
    /// `repo` is what the computer a `host_run` names said about the folder (`repo_facts`).
    pub fn charter_cover(
        &self,
        tool: &str,
        args: &Value,
        tainted: bool,
        repo: Option<&RepoFacts>,
    ) -> Option<CharterCover> {
        let now = chrono::Utc::now().timestamp();
        // The chat's own charter first, then the owner's walk-away mode (`hq_core::walk_away`),
        // which covers every chat. Either may cover the call; the floor is checked in both.
        [self.scope.as_str(), hq_core::walk_away::SCOPE]
            .into_iter()
            .find_map(|scope| self.cover_in(scope, tool, args, tainted, repo, now))
    }

    fn cover_in(
        &self,
        scope: &str,
        tool: &str,
        args: &Value,
        tainted: bool,
        repo: Option<&RepoFacts>,
        now: i64,
    ) -> Option<CharterCover> {
        let row = match hq_db::charters::active_for_scope(&self.db, scope, now) {
            Ok(Some(row)) => row,
            Ok(None) => return None,
            Err(e) => {
                tracing::warn!(%e, "owner approval: reading the charter failed");
                return None;
            }
        };
        let charter = match row.charter() {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(%e, "owner approval: the stored charter is not valid");
                return None;
            }
        };
        let log = |class: &str, subject: &str, verdict: &str, why: &str| {
            if let Err(e) = hq_db::charters::append(
                &self.db,
                &row.id,
                (class, tool, subject, verdict, why),
                now,
            ) {
                tracing::warn!(%e, "owner approval: logging a charter decision failed");
            }
        };
        let Some(mut call) = hq_tools::charter::classify_in(
            tool,
            args,
            working_dir().as_deref(),
            charter.is_walk_away(),
            repo,
        ) else {
            // A tool no class names: only a grant the owner answered "for this charter".
            let granted =
                hq_db::charters::grant_covers(&self.db, &row.id, tool, args, now).unwrap_or(false);
            if granted {
                log("grant", "", "covered", "");
                return Some(CharterCover {
                    charter_id: row.id,
                    class: "grant".into(),
                    confine: None,
                    host_run: false,
                });
            }
            return None;
        };
        let class_name = call.class_name();
        let subject = hq_tools::charter::subject_of(&call);
        let hq_tools::charter::Classified::Work(class, ref mut work) = call else {
            // The floor: asks, whatever the charter or a grant says.
            let verdict = charter.covers(&call.act(false), &row.state(now));
            log(&class_name, &subject, verdict.verdict(), verdict.why());
            return None;
        };
        // Walk-away is the owner's own decision to leave HQ running and not be asked: what the
        // chat read does not stop it (their word, 2026-12-21). A chat's own charter keeps the rule.
        // The floor above, and every rule that forces a card by itself, still apply.
        let tainted = tainted && !charter.is_walk_away();
        if tainted
            && (matches!(
                class,
                Class::WorktreeWork | Class::Publish | Class::OwnSettings
            ) || work.beyond)
        {
            log(
                &class_name,
                &subject,
                "outside",
                "the chat read outside text",
            );
            return None;
        }
        let mut confine = None;
        if class == Class::WorktreeWork && work.folder.is_none() {
            // The shell and the file tools name no folder: files are read from their paths, and a
            // shell command is covered by confining its sandbox to the charter's folders.
            let listed: Vec<PathBuf> = if charter.is_walk_away() {
                // Walk-away reaches the project folders the owner works in, by their usual places.
                dirs::home_dir()
                    .map(|h| hq_core::work_folder::usual_roots(&h, &charter.scope().folders))
                    .unwrap_or_default()
            } else {
                charter.scope().folders.iter().map(PathBuf::from).collect()
            };
            let roots: Vec<PathBuf> = listed
                .iter()
                .filter_map(|f| folder_scope::grantable(f, None).ok())
                .collect();
            if roots.is_empty() || !folder_scope::is_coverable(tool) {
                return None;
            }
            if tool == folder_scope::BASH_TOOL {
                crate::bash_sandbox::available_backend_for(false)?;
                work.folder = roots.first().map(|r| r.to_string_lossy().into_owned());
                confine = Some(roots);
            } else if let Some(root) = folder_scope::file_call_root(tool, args, &roots) {
                work.folder = Some(root.to_string_lossy().into_owned());
            }
        }
        let own_helper = work
            .recipient
            .as_deref()
            .is_some_and(|id| self.drives_session(id));
        let verdict = charter.covers(&call.act(own_helper), &row.state(now));
        log(&class_name, &subject, verdict.verdict(), verdict.why());
        match verdict {
            Cover::Covered => Some(CharterCover {
                charter_id: row.id,
                class: class_name,
                confine,
                host_run: tool == hq_tools::host_run::TOOL,
            }),
            _ => None,
        }
    }
}

impl GovernedTool {
    /// A turn HQ started itself (a pulse, a driver or a follow-up) has nobody to ask, and a command
    /// on a computer used to end there even when the owner had given the chat a charter for exactly
    /// that work. It runs now when the chat's charter covers it, the same way it would in a chat the
    /// owner is in: builds and tests inside the charter's folders, never a push to a default branch,
    /// never what a rule of its own sends to the owner. Only `host_run` is lifted here: a call that
    /// is refused because the turn read outside text still waits for the owner.
    ///
    /// Returns `true` when the call is covered (and marks it the way an approval would).
    pub(super) async fn unattended_charter_cover(&self, args: &mut Value) -> bool {
        let tool = self.inner.name();
        if tool != hq_tools::host_run::TOOL || !self.taint.is_unattended() {
            return false;
        }
        let Some(raiser) = &self.park_raiser else {
            return false;
        };
        let approval = raiser.approval();
        // A look outside what such a turn may do by itself waits, except while the owner is away.
        if (host_probe_asks(tool, args, &self.taint) && approval.walking_away().is_none())
            || tainted_reason_for(tool, self.inner.category(), args, &self.taint).is_some()
        {
            return false;
        }
        self.charter_covers(approval, args).await
    }

    /// Whether a charter covers this call, which then carries every mark its tool needs to run it.
    pub(super) async fn charter_covers(&self, approval: &OwnerApproval, args: &mut Value) -> bool {
        let tool = self.inner.name();
        let away = tool == hq_tools::host_run::TOOL && approval.walking_away().is_some();
        // What is checked out and where `origin` goes are the computer's to say, not the hub's disk.
        let repo = if away && walk_away::needs_repo_facts(args) {
            repo_facts::read(args).await
        } else {
            None
        };
        let cover = approval.charter_cover(tool, args, self.taint.is_tainted(), repo.as_ref());
        let Some(cover) = cover else {
            return away && self.clean_push_while_away(approval, args).await;
        };
        if let Some(roots) = &cover.confine
            && let Some(map) = args.as_object_mut()
        {
            map.insert(
                folder_scope::CONFINE_ARG.into(),
                roots.iter().map(|r| r.to_string_lossy()).collect(),
            );
        }
        if cover.host_run {
            Self::mark_host_run(args);
            Self::mark_pushed_scanned(tool, args);
            hq_tools::host_run::restore::mark_cover(args);
        }
        true
    }

    /// A push of a feature branch to a repository the walk-away does not list, which is most of the
    /// owner's: it goes when everything it would send was read on its computer and is clean, the
    /// same check a standing rule needs, and only while the owner is still away when it goes. Not
    /// once the chat has read from a cloud account.
    async fn clean_push_while_away(&self, approval: &OwnerApproval, args: &mut Value) -> bool {
        if !rule::pushes_one_branch(args) || self.taint.used_cloud() || approval.push_tripped() {
            return false;
        }
        let Some((Some(project), outbound::Verdict::Clear(_))) =
            outbound::check_rule_push(args).await
        else {
            return false;
        };
        let db = approval.db.clone();
        rule::vouch(args, move || {
            hq_db::charters::walking_away(&db, chrono::Utc::now().timestamp())
        });
        Self::mark_host_run(args);
        Self::mark_rule(args, &project);
        true
    }
}
