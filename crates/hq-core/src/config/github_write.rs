//! `github_write:` — the repositories the `github_write` tool may push branches to.

use serde::{Deserialize, Serialize};

/// With a connected GitHub App the repositories are the ones the person picked on GitHub, and
/// `repos` is not read. Without an App, it is the allowlist, and an empty list refuses every call. The list is the
/// owner's alone; `config_edit` has no such key and agents cannot write the config file.
///
/// Keys of the retired `hq_coder` queue (`dispatch_tasks`, `dispatch_model`, `task_budget_usd`,
/// `task_budget_max_usd`, `budget_autoraise`) are no longer read; an old config that still has them
/// loads, and they are ignored.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct GithubWriteConfig {
    /// Repositories as `owner/name`.
    #[serde(default)]
    pub repos: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_config_with_the_retired_queue_keys_still_loads() {
        let yaml =
            "repos: [o/r]\ndispatch_tasks: true\ntask_budget_usd: 0.5\nbudget_autoraise: false\n";
        let config: GithubWriteConfig = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(config.repos, vec!["o/r".to_string()]);
    }
}
