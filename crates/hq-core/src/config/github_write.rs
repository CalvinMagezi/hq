//! `github_write:` — the repositories the `github_write` tool may push branches to.

use serde::{Deserialize, Serialize};

/// With a connected GitHub App the repositories are the ones the person picked on GitHub, and
/// `repos` is not read. Without an App, it is the allowlist, and an empty list refuses every call. The list is the
/// owner's alone; `config_edit` has no such key and agents cannot write the config file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GithubWriteConfig {
    /// Repositories as `owner/name`.
    #[serde(default)]
    pub repos: Vec<String>,
    /// Let the daemon pick up open tasks tagged `edge-task` by itself and work them with the
    /// `edge-coding-worker` skill (`edge-worker-dispatch`). On by default: it does nothing until
    /// GitHub is connected or `repos` is listed.
    #[serde(default = "default_dispatch_tasks")]
    pub dispatch_tasks: bool,
    /// The backend (or the model one serves) that drives each dispatched task, for example a
    /// cheaper model than the chat's own chain. Unset, the chat's chain drives it.
    #[serde(default)]
    pub dispatch_model: Option<String>,
    /// What one queued task may spend on models to start with, in US dollars. HQ may raise it
    /// (`budget_autoraise`); a task that still runs out waits for a raise. It can only lower
    /// `budget.session_cap_usd`.
    #[serde(default = "default_task_budget_usd")]
    pub task_budget_usd: f64,
    /// The most a budget set from a chat may be. Only the owner can change this.
    #[serde(default = "default_task_budget_max_usd")]
    pub task_budget_max_usd: f64,
    /// A job that runs on the default budget may have it raised by HQ, a step at a time, up to
    /// `task_budget_max_usd`, so it does not stop a few cents short. A budget the owner named is
    /// never raised this way. Off: every job waits at its budget until the owner raises it.
    #[serde(default = "default_budget_autoraise")]
    pub budget_autoraise: bool,
}

fn default_budget_autoraise() -> bool {
    true
}

fn default_task_budget_max_usd() -> f64 {
    5.0
}

fn default_dispatch_tasks() -> bool {
    true
}

fn default_task_budget_usd() -> f64 {
    0.50
}

impl Default for GithubWriteConfig {
    fn default() -> Self {
        Self {
            repos: Vec::new(),
            dispatch_tasks: default_dispatch_tasks(),
            dispatch_model: None,
            task_budget_usd: default_task_budget_usd(),
            task_budget_max_usd: default_task_budget_max_usd(),
            budget_autoraise: default_budget_autoraise(),
        }
    }
}
