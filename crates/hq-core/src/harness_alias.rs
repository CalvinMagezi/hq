//! Alternate names for a coding-agent harness, shared by routing, quotas and the scorecard.

/// Aliases accepted in addition to each spec's canonical `harness` name
/// (relay/dispatch paths already map "agy"/"jetski" etc.; sessions match).
const ALIASES: &[(&str, &str)] = &[("agy", "antigravity")];

/// Map an alias to its canonical harness name; unknown names pass through.
pub fn canonical_name(harness: &str) -> &str {
    ALIASES
        .iter()
        .find(|(alias, _)| *alias == harness)
        .map(|(_, canonical)| *canonical)
        .unwrap_or(harness)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_live_cap_holds_under_either_name() {
        let mut limits = crate::config::SpawnLimitsConfig::default();
        limits.max_live_per_harness.insert("antigravity".into(), 2);
        assert_eq!(limits.live_for_harness("agy"), Some(2));
        assert_eq!(limits.live_for_harness("codex"), None);
    }
}
