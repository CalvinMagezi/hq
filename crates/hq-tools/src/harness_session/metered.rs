//! Which lanes cost money by the call, so routing spends a plan's allowance first.
//!
//! A lane is metered when its profile says so (`agent_host.harness_profiles.<name>.metered`), or
//! when the profile's `env` carries a non-empty `*_API_KEY` and says nothing either way. A built-in
//! agent with no profile is never metered: HQ cannot see its key, and guessing would move an
//! owner's own order for no reason. `choose::pick_with` puts a metered lane behind the ones that
//! are not, never out of the running.

use hq_core::config::AgentHostConfig;

/// Whether `name` is paid by the call.
pub fn is_metered(cfg: &AgentHostConfig, name: &str) -> bool {
    let canon = super::spec::canonical_name(name);
    let Some(profile) = cfg
        .harness_profiles
        .get(name)
        .or_else(|| cfg.harness_profiles.get(canon))
    else {
        return false;
    };
    profile.metered.unwrap_or_else(|| {
        profile
            .env
            .iter()
            .any(|(k, v)| k.ends_with("_API_KEY") && !v.trim().is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::config::HarnessProfileConfig;

    fn cfg(profile: HarnessProfileConfig) -> AgentHostConfig {
        let mut c = AgentHostConfig::default();
        c.harness_profiles.insert("gateway".into(), profile);
        c
    }

    #[test]
    fn an_api_key_in_the_profile_env_marks_it_metered_unless_the_owner_says_otherwise() {
        let keyed = HarnessProfileConfig {
            base: "claude-code".into(),
            env: [("ANTHROPIC_API_KEY".to_string(), "x".to_string())].into(),
            ..Default::default()
        };
        assert!(is_metered(&cfg(keyed.clone()), "gateway"));
        let said_no = HarnessProfileConfig {
            metered: Some(false),
            ..keyed.clone()
        };
        assert!(!is_metered(&cfg(said_no), "gateway"));
        let empty = HarnessProfileConfig {
            env: [("ANTHROPIC_API_KEY".to_string(), " ".to_string())].into(),
            ..keyed
        };
        assert!(!is_metered(&cfg(empty), "gateway"));
    }

    #[test]
    fn a_plain_profile_and_a_built_in_agent_are_not_metered_but_a_flag_makes_one() {
        let plain = HarnessProfileConfig {
            base: "codex".into(),
            ..Default::default()
        };
        assert!(!is_metered(&cfg(plain.clone()), "gateway"));
        assert!(!is_metered(&cfg(plain.clone()), "claude-code"));
        let flagged = HarnessProfileConfig {
            metered: Some(true),
            ..plain
        };
        assert!(is_metered(&cfg(flagged), "gateway"));
    }
}
