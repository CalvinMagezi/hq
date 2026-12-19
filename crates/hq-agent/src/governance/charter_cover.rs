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
//! what they can do is bounded by their shapes.

use std::path::PathBuf;

use hq_core::charter::Class;
use hq_core::envelope::Cover;
use serde_json::Value;

use super::OwnerApproval;
use super::folder_scope;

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
    /// Whether the chat's charter covers `tool` with `args`, so it runs with no card. Everything
    /// that is not covered, floor or outside the scope, asks as it always did. A store that cannot
    /// be read covers nothing. Every covered call, and every call left to the owner, is logged.
    pub fn charter_cover(&self, tool: &str, args: &Value, tainted: bool) -> Option<CharterCover> {
        let now = chrono::Utc::now().timestamp();
        let row = match hq_db::charters::active_for_scope(&self.db, &self.scope, now) {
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
        let Some(mut call) = hq_tools::charter::classify(tool, args, working_dir().as_deref())
        else {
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
        if tainted && matches!(class, Class::WorktreeWork | Class::Publish) {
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
            let roots: Vec<PathBuf> = charter
                .scope()
                .folders
                .iter()
                .filter_map(|f| folder_scope::grantable(std::path::Path::new(f), None).ok())
                .collect();
            if roots.is_empty() || !folder_scope::is_coverable(tool) {
                return None;
            }
            if tool == folder_scope::BASH_TOOL {
                if crate::bash_sandbox::available_backend_for(false).is_none() {
                    return None;
                }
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
