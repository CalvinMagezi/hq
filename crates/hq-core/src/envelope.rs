//! The job envelope: what a job card lets helpers do without asking, as one question,
//! `covers(action, scope)`, plus the floor under it that no card can lower
//! (`docs/security/JOB_ENVELOPES.md`; plan: the zero-friction helper autonomy note, pillars 2, 3, 5).
//!
//! Nothing here reads a database or the network, and no text a model wrote reaches it: an
//! [`Action`] is built by Rust code from facts the runtime observed (the host a spawn names, the
//! repository the host saw on a worktree's `origin`, the decision `grants::classify` made).
//!
//! The answer is one of four:
//!
//! - [`Cover::Covered`]: the card allows it. The caller goes on without asking and appends the
//!   action to the audit log.
//! - [`Cover::Outside`]: the card does not reach it (another repository, the default branch, the
//!   helper cap, the spend cap, an expired card). The caller asks the owner as it always did.
//! - [`Cover::Owner`]: the floor. Irreversible or outward actions the owner decides, with or
//!   without a card (a merge, more money, a message under their name, a delete outside the
//!   worktree, a change to HQ's own rules).
//! - [`Cover::Halt`]: an action no job of this kind has a reason to attempt (a secret file, a login
//!   folder, a raw IP address). The caller pauses the helper and tells the owner once.

use std::net::IpAddr;
use std::path::{Component, Path};

use crate::grants::{Capability, Decision, GrantRequest, RefuseReason};
use crate::job_card::JobCard;

/// What an action is, for the log. Stable strings: the audit log and the return brief group by it.
pub mod kind {
    pub const SPAWN: &str = "spawn_helper";
    pub const GRANT: &str = "sandbox_grant";
    pub const PUSH: &str = "push_branch";
    pub const PR: &str = "open_pr";
    pub const LOCAL: &str = "local_work";
    pub const MERGE: &str = "merge";
    pub const SPEND: &str = "raise_spend";
    pub const SEND: &str = "send_external";
    pub const DELETE: &str = "delete_outside_worktree";
    pub const SECURITY: &str = "edit_hq_security";
    pub const SECRET: &str = "read_secret";
    pub const SPEND_CAP: &str = "spend_cap_reached";
}

/// Work that stays inside a worktree, a helper HQ started, the vault or a task: the always
/// autonomous list. It needs no card, and it is logged when a card is in force.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Local {
    /// Edits, commits, builds, tests and lints in the helper's own worktree.
    WorktreeWork,
    /// Steering, restarting and stopping a helper HQ started inside a work root.
    HelperControl,
    /// A vault note, or a task's status or comment.
    VaultOrTask,
}

#[derive(Debug, Clone, Copy)]
pub enum Action<'a> {
    /// Start a helper on `host` in `cwd` (an empty host is the card's own).
    SpawnHelper {
        host: &'a str,
        cwd: &'a str,
    },
    /// A helper's sandbox request, with what `grants::classify` decided about it. The envelope
    /// never widens a decision: `Approve` is covered, `Ask` is outside, `Refuse` is a halt.
    SandboxGrant {
        request: &'a GrantRequest,
        decision: &'a Decision,
    },
    /// Push `branch` to `repo`, as the host observed the worktree's `origin`.
    PushBranch {
        repo: &'a str,
        branch: &'a str,
    },
    /// Open or update a pull request in `repo` from the card's branch.
    OpenPr {
        repo: &'a str,
    },
    Local(Local),
    // The floor: the owner's, card or no card.
    Merge,
    RaiseSpend,
    SendExternal,
    DeleteOutsideWorktree,
    EditHqSecurity,
    /// A read of a file that holds a secret.
    ReadSecret {
        path: &'a str,
    },
}

/// What is true now about the job, set by the caller from the database and the clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct Scope {
    /// Seconds since the card was made.
    pub age_secs: i64,
    /// Helpers the card has started (slots held count).
    pub helpers_started: i64,
    /// What the card's helpers have spent so far, in US cents.
    pub spent_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cover {
    Covered,
    Outside(String),
    Owner(&'static str),
    Halt(String),
}

impl Cover {
    /// The word the audit log stores.
    pub fn verdict(&self) -> &'static str {
        match self {
            Self::Covered => "covered",
            Self::Outside(_) => "outside",
            Self::Owner(_) => "owner",
            Self::Halt(_) => "halt",
        }
    }

    /// The why, in words the owner can read; empty for a covered action.
    pub fn why(&self) -> &str {
        match self {
            Self::Covered => "",
            Self::Outside(s) | Self::Halt(s) => s,
            Self::Owner(s) => s,
        }
    }

    pub fn is_covered(&self) -> bool {
        matches!(self, Self::Covered)
    }
}

impl Action<'_> {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::SpawnHelper { .. } => kind::SPAWN,
            Self::SandboxGrant { .. } => kind::GRANT,
            Self::PushBranch { .. } => kind::PUSH,
            Self::OpenPr { .. } => kind::PR,
            Self::Local(_) => kind::LOCAL,
            Self::Merge => kind::MERGE,
            Self::RaiseSpend => kind::SPEND,
            Self::SendExternal => kind::SEND,
            Self::DeleteOutsideWorktree => kind::DELETE,
            Self::EditHqSecurity => kind::SECURITY,
            Self::ReadSecret { .. } => kind::SECRET,
        }
    }

    /// What the log records about the target. Names a repository, branch, host, grant kind or
    /// folder, never a value: a secret path is recorded as the class it fell in.
    pub fn subject(&self) -> String {
        match self {
            Self::SpawnHelper { host, cwd } => format!("{host}:{cwd}"),
            Self::SandboxGrant { request, .. } => {
                let c = match request.capability {
                    Capability::FsWrite => "fs_write",
                    Capability::FsRead => "fs_read",
                    Capability::Loopback => "loopback",
                    Capability::Egress => "egress",
                };
                if secret_path(&request.resource) || is_ip_host(&request.resource) {
                    format!("{c}: (withheld)")
                } else {
                    format!("{c}: {}", request.resource)
                }
            }
            Self::PushBranch { repo, branch } => format!("{repo}@{branch}"),
            Self::OpenPr { repo } => (*repo).to_string(),
            Self::Local(l) => format!("{l:?}"),
            Self::ReadSecret { .. } => "a secret file".to_string(),
            Self::Merge
            | Self::RaiseSpend
            | Self::SendExternal
            | Self::DeleteOutsideWorktree
            | Self::EditHqSecurity => String::new(),
        }
    }
}

/// The floor: `Some(why)` for an action the owner decides whatever any card says. This is the one
/// table for pillar 3, and it only grows. The card is never consulted for these.
pub fn owner_floor(action: &Action<'_>) -> Option<&'static str> {
    Some(match action {
        Action::Merge => {
            "merging a pull request or pushing to a default or release branch is yours to decide"
        }
        Action::RaiseSpend => "raising what a job may spend is yours to decide",
        Action::SendExternal => "sending a message under your name is yours to decide",
        Action::DeleteOutsideWorktree => {
            "deleting outside a helper's own worktree is yours to decide"
        }
        Action::EditHqSecurity => {
            "changing HQ's rules, logins or paired computers is yours to decide"
        }
        _ => return None,
    })
}

/// Whether `path` names a file or folder that holds a secret: an env file, a key, a cloud or
/// shell login, a keychain. Looser than the sandbox's own refusal on purpose: it can only make a
/// helper pause, never let one through.
pub fn secret_path(path: &str) -> bool {
    let p = Path::new(path.trim());
    let parts: Vec<String> = p
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    const DIRS: &[&str] = &[
        ".ssh",
        ".aws",
        ".gnupg",
        ".kube",
        ".azure",
        ".docker",
        ".netrc",
        ".npmrc",
        ".pypirc",
        "keychains",
        ".password-store",
    ];
    if parts.iter().any(|s| DIRS.contains(&s.as_str())) {
        return true;
    }
    let Some(name) = parts.last() else {
        return false;
    };
    name == ".env"
        || name.starts_with(".env.")
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
        || name.contains("secret")
        || name.contains("credential")
}

fn is_ip_host(resource: &str) -> bool {
    let host = resource.trim();
    let host = host.strip_prefix('[').unwrap_or(host);
    // `host:port`, `[v6]:port`, a bare address.
    let candidates = [
        host.to_string(),
        host.rsplit_once("]:")
            .map(|(h, _)| h.to_string())
            .unwrap_or_default(),
        host.rsplit_once(':')
            .map(|(h, _)| h.to_string())
            .unwrap_or_default(),
    ];
    candidates
        .iter()
        .any(|c| c.trim_end_matches(']').parse::<IpAddr>().is_ok())
}

impl JobCard {
    /// Whether this card lets `action` happen without asking the owner. See the module docs for
    /// the four answers. The floor is checked before the card, so no card can cover it.
    pub fn covers(&self, action: &Action<'_>, scope: &Scope) -> Cover {
        if let Some(why) = owner_floor(action) {
            return Cover::Owner(why);
        }
        match action {
            // A secret is a halt whatever else is true: no job here has a reason to read one.
            Action::ReadSecret { .. } => {
                return Cover::Halt("the helper tried to read a file that holds a secret".into());
            }
            Action::SandboxGrant { request, decision } => {
                if let Decision::Refuse(why) = decision
                    && matches!(why, RefuseReason::Credentials | RefuseReason::HomeRoot)
                {
                    return Cover::Halt(format!(
                        "the helper asked to open something it should never touch: {}",
                        why.text()
                    ));
                }
                if request.capability == Capability::Egress && is_ip_host(&request.resource) {
                    return Cover::Halt(
                        "the helper asked to reach a raw network address, not a named site".into(),
                    );
                }
            }
            // Stopping a helper or writing a note never depends on a card or its clock.
            Action::Local(_) => return Cover::Covered,
            _ => {}
        }
        if scope.age_secs >= self.time_limit_secs() {
            return Cover::Outside("the job card's time is up".into());
        }
        if let Some(cap) = self.spend_cap_cents()
            && scope.spent_cents >= cap
        {
            return Cover::Outside("the job has spent what its card allowed".into());
        }
        match action {
            Action::SpawnHelper { host, cwd } => {
                let host = host.trim();
                if !host.is_empty() && host != self.host() {
                    return Cover::Outside(format!(
                        "the card is for the computer {}, not {host}",
                        self.host()
                    ));
                }
                if !self.covers_folder(cwd) {
                    return Cover::Outside(format!(
                        "the card covers {} and what is inside it",
                        self.folder()
                    ));
                }
                if scope.helpers_started >= self.max_helpers() {
                    return Cover::Outside(format!(
                        "the card allows {} helpers and they were all started",
                        self.max_helpers()
                    ));
                }
                Cover::Covered
            }
            Action::SandboxGrant { decision, .. } => match decision {
                Decision::Approve(_) => Cover::Covered,
                Decision::Ask(why) => Cover::Outside(why.text().to_string()),
                Decision::Refuse(why) => Cover::Outside(why.text().to_string()),
            },
            Action::PushBranch { repo, branch } => match self.allows_push(repo, branch) {
                Ok(()) => Cover::Covered,
                Err(why) => Cover::Outside(why),
            },
            Action::OpenPr { repo } => {
                if repo.trim().eq_ignore_ascii_case(self.repo()) {
                    Cover::Covered
                } else {
                    Cover::Outside(format!(
                        "the card allows pull requests in {} only",
                        self.repo()
                    ))
                }
            }
            // Handled above.
            Action::Local(_)
            | Action::ReadSecret { .. }
            | Action::Merge
            | Action::RaiseSpend
            | Action::SendExternal
            | Action::DeleteOutsideWorktree
            | Action::EditHqSecurity => Cover::Covered,
        }
    }
}

#[cfg(test)]
mod tests;
