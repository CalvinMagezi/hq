//! Claude Code: the login Claude Code itself keeps, sent to Anthropic's usage endpoint.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use hq_core::quota::{Confidence, LaneQuota, QuotaSource, QuotaWindow, WindowKind};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{HTTP_TIMEOUT, LOCAL_CMD_TIMEOUT, OUTPUT_CAP_BYTES, clamp_percent, run_capture};

const LANE: &str = "claude";
const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const BETA_HEADER: &str = "oauth-2025-04-20";
const KEYCHAIN_SERVICE: &str = "Claude Code-credentials";

/// One Claude Code profile lane with its own `CLAUDE_CONFIG_DIR`.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ProfileSpec {
    pub lane: String,
    #[serde(default)]
    pub config_dir: Option<String>,
}

/// The login as the credentials file or keychain item stores it. `Debug` is deliberately absent.
struct Login {
    token: String,
    plan: Option<String>,
}

/// Derives Claude Code's macOS Keychain service name for `config_dir` (`CLAUDE_CONFIG_DIR`).
///
/// Matches Claude Code's runtime behavior: when `CLAUDE_CONFIG_DIR` is unset or empty, the
/// default `"Claude Code-credentials"` item is used; otherwise the first 8 lowercase hex
/// characters of `SHA-256(config_dir)` (raw string, unnormalized) are appended with a hyphen.
pub(crate) fn keychain_service(config_dir: Option<&str>) -> String {
    match config_dir.filter(|d| !d.is_empty()) {
        None => KEYCHAIN_SERVICE.to_string(),
        Some(dir) => {
            let digest = Sha256::digest(dir.as_bytes());
            format!(
                "{KEYCHAIN_SERVICE}-{:02x}{:02x}{:02x}{:02x}",
                digest[0], digest[1], digest[2], digest[3]
            )
        }
    }
}

fn keychain_argv(service: &str) -> Vec<String> {
    ["security", "find-generic-password", "-s", service, "-w"]
        .map(String::from)
        .to_vec()
}

fn parse_login(raw: &str) -> Option<Login> {
    let v: Value = serde_json::from_str(raw.trim()).ok()?;
    let oauth = v.get("claudeAiOauth")?;
    let token = oauth.get("accessToken")?.as_str()?.to_string();
    let plan = oauth
        .get("subscriptionType")
        .and_then(Value::as_str)
        .map(str::to_string);
    (!token.is_empty()).then_some(Login { token, plan })
}

fn from_keychain(service: &str) -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let argv = keychain_argv(service);
    run_capture(&argv, None, LOCAL_CMD_TIMEOUT, OUTPUT_CAP_BYTES)
        .ok()
        .map(|c| c.stdout)
}

fn credentials_path(config_dir: Option<&str>, home: Option<&OsStr>) -> Option<PathBuf> {
    match config_dir.filter(|d| !d.is_empty()) {
        Some(dir) => Some(Path::new(dir).join(".credentials.json")),
        None => Some(Path::new(home?).join(".claude/.credentials.json")),
    }
}

fn from_file(config_dir: Option<&str>) -> Option<String> {
    let home = std::env::var_os("HOME");
    let path = credentials_path(config_dir, home.as_deref())?;
    std::fs::read_to_string(path).ok()
}

fn load_login_with<K, F>(config_dir: Option<&str>, read_keychain: K, read_file: F) -> Option<Login>
where
    K: FnOnce(&str) -> Option<String>,
    F: FnOnce(Option<&str>) -> Option<String>,
{
    let service = keychain_service(config_dir);
    read_keychain(&service)
        .and_then(|raw| parse_login(&raw))
        .or_else(|| read_file(config_dir).and_then(|raw| parse_login(&raw)))
}

fn window(label: &str, kind: WindowKind, node: Option<&Value>) -> QuotaWindow {
    // A window that has not started comes back null, or with null fields: nothing used yet.
    let used = node
        .and_then(|n| n.get("utilization"))
        .and_then(Value::as_f64)
        .and_then(clamp_percent)
        .unwrap_or(0.0);
    let resets_at = node
        .and_then(|n| n.get("resets_at"))
        .and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc));
    QuotaWindow {
        pool: None,
        label: label.to_string(),
        kind,
        used_percent: Some(used),
        remaining: None,
        resets_at,
    }
}

/// The usage body as windows. `None` when it has neither window key, so it is not a usage body.
pub(crate) fn parse_usage(body: &Value) -> Option<Vec<QuotaWindow>> {
    if body.get("five_hour").is_none() && body.get("seven_day").is_none() {
        return None;
    }
    Some(vec![
        window("5 hours", WindowKind::FiveHour, body.get("five_hour")),
        window("7 days", WindowKind::Weekly, body.get("seven_day")),
    ])
}

/// Why no login was found, with the two places it was looked for, so a person can tell a locked
/// Keychain or a profile folder that moved from a login that was never made.
fn no_login_reason(config_dir: Option<&str>) -> String {
    let service = keychain_service(config_dir);
    let file = match config_dir.filter(|d| !d.is_empty()) {
        Some(dir) => format!("{dir}/.credentials.json"),
        None => "~/.claude/.credentials.json".to_string(),
    };
    if cfg!(target_os = "macos") {
        format!(
            "no Claude Code login found: the Keychain item \"{service}\" could not be read (locked, no approval, or not there) and {file} does not exist"
        )
    } else {
        format!("no Claude Code login found: {file} does not exist")
    }
}

/// The usage endpoint's failure in words, the one a login that ran out has its own advice.
fn endpoint_reason(error: &str) -> String {
    if error.contains("401") || error.contains("403") {
        format!(
            "usage endpoint: {error}; the Claude Code login has probably expired, open Claude Code once to refresh it"
        )
    } else {
        format!("usage endpoint: {error}")
    }
}

fn unknown(lane: &str, reason: &str) -> LaneQuota {
    LaneQuota::unknown(lane, QuotaSource::Api, reason)
}

fn read_profile_with<K, F, H>(
    lane: &str,
    config_dir: Option<&str>,
    read_keychain: K,
    read_file: F,
    fetch_usage: H,
) -> LaneQuota
where
    K: FnOnce(&str) -> Option<String>,
    F: FnOnce(Option<&str>) -> Option<String>,
    H: FnOnce(&str) -> Result<Value, String>,
{
    let Some(login) = load_login_with(config_dir, read_keychain, read_file) else {
        return unknown(lane, &no_login_reason(config_dir));
    };
    let body = match fetch_usage(&login.token) {
        Ok(b) => b,
        Err(e) => return unknown(lane, &endpoint_reason(&e)),
    };
    let Some(windows) = parse_usage(&body) else {
        return unknown(lane, "usage endpoint answered in an unknown shape");
    };
    LaneQuota {
        lane: lane.into(),
        account: login.plan,
        windows,
        source: QuotaSource::Api,
        observed_at: Utc::now(),
        confidence: Confidence::Live,
        reason: None,
    }
}

pub(crate) fn read_profile(lane: &str, config_dir: Option<&str>) -> LaneQuota {
    read_profile_with(lane, config_dir, from_keychain, from_file, |token| {
        let headers = [
            ("Authorization", format!("Bearer {token}")),
            ("anthropic-beta", BETA_HEADER.to_string()),
        ];
        super::http_get_json(USAGE_URL, &headers, HTTP_TIMEOUT)
    })
}

pub(crate) fn read() -> LaneQuota {
    read_profile(LANE, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let path = format!("{}/tests/fixtures/quota/{name}", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn both_windows_are_read() {
        let w = parse_usage(&fixture("claude_usage.json")).unwrap();
        assert_eq!(w[0].kind, WindowKind::FiveHour);
        assert_eq!(w[0].used_percent, Some(42.0));
        assert_eq!(w[1].kind, WindowKind::Weekly);
        assert_eq!(w[1].used_percent, Some(17.5));
        assert!(w[1].resets_at.is_some());
    }

    #[test]
    fn a_window_that_has_not_started_is_zero_not_unknown() {
        let w = parse_usage(&fixture("claude_usage_null.json")).unwrap();
        assert_eq!(w[0].used_percent, Some(0.0));
        assert!(w[0].resets_at.is_none());
        assert_eq!(w[1].used_percent, Some(0.0));
    }

    #[test]
    fn a_body_with_no_window_is_not_a_reading() {
        assert!(parse_usage(&serde_json::json!({"error": "x"})).is_none());
    }

    #[test]
    fn the_login_is_read_from_the_credentials_json() {
        let raw = r#"{"claudeAiOauth":{"accessToken":"t-fake","subscriptionType":"max"}}"#;
        let l = parse_login(raw).unwrap();
        assert_eq!(
            (l.token.as_str(), l.plan.as_deref()),
            ("t-fake", Some("max"))
        );
        assert!(parse_login("{}").is_none());
    }

    #[test]
    fn keychain_service_name_matches_claude_code_derivation() {
        // Default (unset or empty CLAUDE_CONFIG_DIR) uses the unsuffixed service name.
        assert_eq!(keychain_service(None), "Claude Code-credentials");
        assert_eq!(keychain_service(Some("")), "Claude Code-credentials");

        // Non-empty CLAUDE_CONFIG_DIR appends the first 8 lowercase hex chars of SHA-256 of the
        // raw string (no path normalization, no tilde expansion, even when pointing at ~/.claude).
        assert_eq!(
            keychain_service(Some("/Users/example/.claude-total")),
            "Claude Code-credentials-17aea30f"
        );
        assert_eq!(
            keychain_service(Some("/Users/example/.claude-total/")),
            "Claude Code-credentials-426b9f6c"
        );
        assert_eq!(
            keychain_service(Some("/Users/example/.claude")),
            "Claude Code-credentials-402b469b"
        );
        assert_eq!(
            keychain_service(Some("~/fake-claude-dir")),
            "Claude Code-credentials-823a7900"
        );
    }

    #[test]
    fn keychain_argv_targets_the_derived_service_name() {
        let svc = keychain_service(Some("/Users/example/.claude-total"));
        assert_eq!(
            keychain_argv(&svc),
            vec![
                "security",
                "find-generic-password",
                "-s",
                "Claude Code-credentials-17aea30f",
                "-w",
            ]
        );
    }

    #[test]
    fn credentials_file_path_isolates_custom_profile_from_default() {
        let home = Some(OsStr::new("/Users/example"));
        assert_eq!(
            credentials_path(None, home),
            Some(PathBuf::from("/Users/example/.claude/.credentials.json"))
        );
        assert_eq!(
            credentials_path(Some(""), home),
            Some(PathBuf::from("/Users/example/.claude/.credentials.json"))
        );
        assert_eq!(
            credentials_path(Some("/Users/example/.claude-total"), home),
            Some(PathBuf::from(
                "/Users/example/.claude-total/.credentials.json"
            ))
        );
    }

    #[test]
    fn custom_profile_quota_lookup_targets_suffixed_keychain_item_only() {
        let default_raw =
            r#"{"claudeAiOauth":{"accessToken":"t-default","subscriptionType":"pro"}}"#;
        let profile_raw = r#"{"claudeAiOauth":{"accessToken":"t-total","subscriptionType":"max"}}"#;
        let expected_service = "Claude Code-credentials-17aea30f";

        // Custom profile reads the suffixed item and returns its own lane and token.
        let mut queried_services = Vec::new();
        let mut used_token = None;
        let q = read_profile_with(
            "claude-total",
            Some("/Users/example/.claude-total"),
            |svc| {
                queried_services.push(svc.to_string());
                match svc {
                    s if s == expected_service => Some(profile_raw.to_string()),
                    "Claude Code-credentials" => Some(default_raw.to_string()),
                    _ => None,
                }
            },
            |_| None,
            |token| {
                used_token = Some(token.to_string());
                Ok(fixture("claude_usage.json"))
            },
        );
        assert_eq!(queried_services, vec![expected_service]);
        assert_eq!(used_token.as_deref(), Some("t-total"));
        assert_eq!(q.lane, "claude-total");
        assert_eq!(q.account.as_deref(), Some("max"));
        assert_eq!(q.confidence, Confidence::Live);

        // When the suffixed item is absent, a custom profile MUST NOT fall back to the default
        // "Claude Code-credentials" item.
        let mut queried_missing = Vec::new();
        let missing = read_profile_with(
            "claude-total",
            Some("/Users/example/.claude-total"),
            |svc| {
                queried_missing.push(svc.to_string());
                (svc == "Claude Code-credentials").then(|| default_raw.to_string())
            },
            |_| None,
            |_| unreachable!("must not call usage endpoint without profile login"),
        );
        assert_eq!(queried_missing, vec![expected_service]);
        assert_eq!(missing.lane, "claude-total");
        assert_eq!(missing.confidence, Confidence::Unknown);

        // Default (non-suffixed) profile reads the default "Claude Code-credentials" item.
        let mut queried_default = Vec::new();
        let default_q = read_profile_with(
            LANE,
            None,
            |svc| {
                queried_default.push(svc.to_string());
                (svc == "Claude Code-credentials").then(|| default_raw.to_string())
            },
            |_| None,
            |token| {
                assert_eq!(token, "t-default");
                Ok(fixture("claude_usage.json"))
            },
        );
        assert_eq!(queried_default, vec!["Claude Code-credentials"]);
        assert_eq!(default_q.lane, "claude");
        assert_eq!(default_q.account.as_deref(), Some("pro"));
        assert_eq!(default_q.confidence, Confidence::Live);
    }
}
