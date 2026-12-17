//! Falling back to another lane when a start fails because the lane is unavailable.
//!
//! A profile lists `fallback` lanes. A start that fails for a reason a different lane would not
//! share (a login that ran out, a quota or rate limit, the agent cap) is tried again on the next
//! lane, and the reply says which lane failed and why. Any other failure (a bad folder, a refused
//! policy, a crash) stops the chain: another lane would fail the same way.

use hq_core::config::HqConfig;
use hq_db::Database;

use super::failover::Kind;

/// Words in a start error that mean the lane, not the request, is the problem.
const UNAVAILABLE_MARKERS: &[&str] = &[
    "authentication",
    "not logged in",
    "please log in",
    "login required",
    "apikeyhelper",
    "sandbox-exec",
    "operation not permitted",
    "subscription",
    "quota",
    "billing",
    "rate limit",
    "credit",
    "too many agents",
    "429",
    "refresh oauth token",
    "sign in again",
    "run `grok login`",
    "run `codex login`",
    "oauth session expired",
    "session has expired",
    "refresh token was rejected",
    "usage limit",
    "resource_exhausted",
];

/// Words in a start error that mean the login was refused (the rest of the markers are limits).
const AUTH_MARKERS: &[&str] = &[
    "authentication required",
    "authentication_error",
    "not logged in",
    "please log in",
    "login required",
    "apikeyhelper",
    "refresh oauth token",
    "sign in again",
    "run `grok login`",
    "run `codex login`",
    "oauth session expired",
    "session has expired",
    "refresh token was rejected",
];

/// A login that could not be refreshed or saved to the Keychain. The sandbox's `Operation not
/// permitted` is often on the same line, which makes it a sign-in problem on this machine and not
/// a sandbox that would not start; a path that only mentions the word is not one.
fn keychain_failure(lower: &str) -> bool {
    lower.contains("could not refresh your login")
        || (lower.contains("keychain")
            && [
                "operation not permitted",
                "can't save",
                "cannot save",
                "refresh",
            ]
            .iter()
            .any(|m| lower.contains(m)))
}

/// Sandbox startup errors are lane-specific too, and should be reported as such in lane health.
const SANDBOX_MARKERS: &[&str] = &["sandbox-exec", "operation not permitted"];

/// Most lanes one start may fall through, so a long or looping list cannot turn into many starts.
pub(super) const MAX_FALLBACKS: usize = 4;

/// Whether `error` says the lane is unavailable rather than the request being wrong.
pub(crate) fn lane_unavailable(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    keychain_failure(&error) || UNAVAILABLE_MARKERS.iter().any(|m| error.contains(m))
}

/// What kind of lane problem `error` is, for a cooldown. `None` for the agent cap, which says
/// nothing about the lane itself, and for anything that is not a lane problem.
pub(crate) fn unavailable_kind(error: &str) -> Option<Kind> {
    let lower = error.to_ascii_lowercase();
    if !lane_unavailable(&lower) {
        return None;
    }
    if keychain_failure(&lower) || AUTH_MARKERS.iter().any(|m| lower.contains(m)) {
        return Some(Kind::Auth);
    }
    if SANDBOX_MARKERS.iter().any(|m| lower.contains(m)) {
        return Some(Kind::Sandbox);
    }
    (lane_unavailable(&lower) && !lower.contains("too many agents")).then_some(Kind::Quota)
}

/// Rests `lane` on `host` for a while after it failed with `kind`, so automatic routing passes it
/// over. Fixed words only: nothing the agent printed is stored.
pub(super) fn cool_down(db: &Database, host: &str, lane: &str, kind: Kind) {
    cool_down_for(db, host, lane, kind, kind.words());
}

/// Words in the launch errors of `preflight` for an agent that never came up.
const STARTUP_MARKERS: &[&str] = &["did not start on host", "ended as soon as it started"];
/// Launch errors that point at a loaded or unreachable host, not at the agent.
const HOST_LOAD_MARKERS: &[&str] = &["the host stopped answering", "no agent registered"];
/// Shorter than a sign-in or limit rest: the next launch may well work.
const STARTUP_COOLDOWN_SECS: i64 = 5 * 60;

/// Whether `error` says the agent's process never came up.
pub(crate) fn startup_failed(error: &str) -> bool {
    STARTUP_MARKERS.iter().any(|m| error.contains(m))
        && !HOST_LOAD_MARKERS.iter().any(|m| error.contains(m))
}

/// Rests a lane whose agent never came up, briefly.
pub(super) fn rest_unstarted(db: &Database, host: &str, lane: &str) {
    // The table knows three kinds; "would not launch" is the sandbox one, with its own words.
    let kind = hq_db::lane_health::KIND_SANDBOX;
    let until = chrono::Utc::now().timestamp() + STARTUP_COOLDOWN_SECS;
    rest(db, host, lane, kind, "it did not start", Some(until));
}

/// `cool_down` with the reason in `words` (a fixed sentence, never agent output).
pub(super) fn cool_down_for(db: &Database, host: &str, lane: &str, kind: Kind, words: &str) {
    rest(db, host, lane, kind.as_str(), words, None);
}

/// Stores one cooldown under the lane's canonical name.
fn rest(db: &Database, host: &str, lane: &str, kind: &str, words: &str, until: Option<i64>) {
    let lane = super::spec::canonical_name(lane);
    if let Err(e) = hq_db::lane_health::record_cooldown(
        db,
        host,
        lane,
        kind,
        words,
        until,
        chrono::Utc::now().timestamp(),
    ) {
        tracing::warn!(host, lane, error = %e, "could not rest a lane that failed");
    }
}

/// The lanes to try after `lane`, in order, without repeats of it or of each other.
pub(super) fn fallbacks_of(cfg: &HqConfig, lane: &str) -> Vec<String> {
    let Some(profile) = cfg.agent_host.harness_profiles.get(lane) else {
        return Vec::new();
    };
    let mut seen = vec![lane.to_string()];
    for next in &profile.fallback {
        if super::spec::is_retired_opencode_in(&cfg.agent_host, next) {
            continue;
        }
        if !seen.contains(next) {
            seen.push(next.clone());
        }
    }
    seen.into_iter().skip(1).take(MAX_FALLBACKS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::config::HarnessProfileConfig;

    fn with_fallback(lane: &str, fallback: &[&str]) -> HqConfig {
        let mut cfg = HqConfig::default();
        cfg.agent_host.harness_profiles.insert(
            lane.to_string(),
            HarnessProfileConfig {
                base: "cursor".into(),
                fallback: fallback.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            },
        );
        cfg
    }

    #[test]
    fn only_a_lane_problem_is_worth_another_lane() {
        assert!(lane_unavailable("Authentication required"));
        assert!(lane_unavailable("hit the rate limit for this plan"));
        assert!(lane_unavailable("host: too many agents (128)"));
        assert!(!lane_unavailable("folder /x does not exist"));
        assert!(!lane_unavailable("the policy refused this start"));
    }

    #[test]
    fn launch_failures_include_platform_and_sandbox_markers() {
        assert!(lane_unavailable("apiKeyHelper failed"));
        assert!(lane_unavailable("sandbox-exec denied the launch"));
        assert!(lane_unavailable("Operation not permitted"));
    }

    #[test]
    fn a_login_and_a_limit_are_told_apart_and_the_agent_cap_is_neither() {
        assert_eq!(
            unavailable_kind("Authentication required"),
            Some(Kind::Auth)
        );
        assert_eq!(unavailable_kind("not logged in"), Some(Kind::Auth));
        assert_eq!(unavailable_kind("hit the rate limit"), Some(Kind::Quota));
        assert_eq!(unavailable_kind("billing problem"), Some(Kind::Quota));
        assert_eq!(unavailable_kind("host: too many agents (128)"), None);
        assert_eq!(unavailable_kind("folder /x does not exist"), None);
    }

    #[test]
    fn a_path_that_says_login_is_not_a_lane_problem() {
        let error = "folder /repo/login-service does not exist";
        assert!(!lane_unavailable(error));
        assert_eq!(unavailable_kind(error), None);
        assert_eq!(unavailable_kind("apiKeyHelper failed"), Some(Kind::Auth));
        assert_eq!(
            unavailable_kind("sandbox-exec: Operation not permitted"),
            Some(Kind::Sandbox)
        );
    }

    #[test]
    fn a_keychain_refresh_failure_is_a_login_problem_never_a_sandbox_one() {
        for error in [
            "Could not refresh your login: can't save to the Keychain, then /login",
            "security: SecKeychainItemModify: Operation not permitted",
            "claude: cannot save to the Keychain: operation not permitted",
        ] {
            assert!(lane_unavailable(error), "{error}");
            assert_eq!(unavailable_kind(error), Some(Kind::Auth), "{error}");
        }
        // A bare sandbox failure and a path that mentions the word stay what they were.
        assert_eq!(
            unavailable_kind("sandbox-exec: Operation not permitted"),
            Some(Kind::Sandbox)
        );
        assert_eq!(
            unavailable_kind("folder /repo/keychain-app does not exist"),
            None
        );
    }

    #[test]
    fn verified_login_and_limit_phrases_are_lane_problems_of_the_right_kind() {
        for error in [
            "Failed to refresh OAuth token",
            "Please sign in again",
            "Sign in again with /login",
            "Run `grok login`",
            "Run `codex login`",
            "OAuth session expired or revoked",
            "Your session has expired",
            "Refresh token was rejected",
        ] {
            assert_eq!(unavailable_kind(error), Some(Kind::Auth), "{error}");
        }
        for error in [
            "You've hit your usage limit",
            "Usage limit reached",
            "RESOURCE_EXHAUSTED",
        ] {
            assert_eq!(unavailable_kind(error), Some(Kind::Quota), "{error}");
        }
    }

    #[test]
    fn the_list_drops_the_lane_itself_and_repeats_and_is_capped() {
        let cfg = with_fallback("a", &["a", "b", "b", "c", "d", "e", "f"]);
        assert_eq!(fallbacks_of(&cfg, "a"), ["b", "c", "d", "e"]);
        assert!(fallbacks_of(&cfg, "unknown").is_empty());
    }

    #[test]
    fn retired_opencode_fallbacks_are_skipped() {
        let mut cfg = with_fallback("a", &["opencode", "opencode-lean", "custom-oc", "b"]);
        cfg.agent_host.harness_profiles.insert(
            "custom-oc".into(),
            HarnessProfileConfig {
                base: "opencode".into(),
                ..Default::default()
            },
        );
        assert_eq!(fallbacks_of(&cfg, "a"), ["b"]);
    }
}
