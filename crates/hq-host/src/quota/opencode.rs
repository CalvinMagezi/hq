//! OpenCode Go: the plan's rolling, weekly and monthly allowance, read with the key `opencode auth
//! login` stored on this machine. A small parser of its own, because this crate does not depend on
//! `hq-llm` (where the provider's reader lives).

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use hq_core::quota::{Confidence, LaneQuota, QuotaSource, QuotaWindow, WindowKind};
use serde_json::Value;

use super::{HTTP_TIMEOUT, clamp_percent, http_get_json};

const LANE: &str = "opencode";
const USAGE_URL: &str = "https://opencode.ai/inference/go/v1/usage";
const USER_AGENT: &str = "agent-hq-host";
const AUTH_PROVIDER: &str = "opencode-go";
const WINDOWS: [(&str, &str, WindowKind); 3] = [
    ("rolling", "5 hours", WindowKind::FiveHour),
    ("weekly", "Week", WindowKind::Weekly),
    ("monthly", "Month", WindowKind::Monthly),
];

fn auth_path() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(data.join("opencode/auth.json"))
}

fn stored_key() -> Option<String> {
    let text = std::fs::read_to_string(auth_path()?).ok()?;
    let auth: Value = serde_json::from_str(&text).ok()?;
    let key = auth.pointer(&format!("/{AUTH_PROVIDER}/key"))?.as_str()?;
    (!key.is_empty()).then(|| key.to_string())
}

/// The windows of a usage body, or none when it carries no recognisable one.
pub(crate) fn parse(body: &Value, now: DateTime<Utc>) -> Option<LaneQuota> {
    let usage = body.get("usage")?;
    let windows: Vec<QuotaWindow> = WINDOWS
        .iter()
        .filter_map(|(key, label, kind)| {
            let node = usage.get(*key)?;
            let used = clamp_percent(node.get("percent")?.as_f64()?)?;
            let resets_at = node
                .get("resetsAt")
                .and_then(Value::as_str)
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.with_timezone(&Utc));
            Some(QuotaWindow {
                pool: None,
                label: (*label).into(),
                kind: *kind,
                used_percent: Some(used),
                remaining: None,
                resets_at,
            })
        })
        .collect();
    (!windows.is_empty()).then_some(LaneQuota {
        lane: LANE.into(),
        account: None,
        windows,
        source: QuotaSource::Api,
        observed_at: now,
        confidence: Confidence::Live,
        reason: None,
    })
}

pub(crate) fn read() -> LaneQuota {
    let unknown = |why: &str| LaneQuota::unknown(LANE, QuotaSource::Api, why);
    let Some(key) = stored_key() else {
        return unknown("not signed in to OpenCode Go: run `opencode auth login`");
    };
    let headers = [
        ("Authorization", format!("Bearer {key}")),
        ("User-Agent", USER_AGENT.to_string()),
    ];
    match http_get_json(USAGE_URL, &headers, HTTP_TIMEOUT) {
        Ok(body) => parse(&body, Utc::now())
            .unwrap_or_else(|| unknown("the usage answer had no allowance windows")),
        Err(why) => unknown(&format!("usage read failed: {why}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_three_windows_are_read() {
        let body = json!({"usage": {
            "rolling": {"status": "ok", "percent": 3, "resetsAt": "2026-12-17T09:53:00Z"},
            "weekly": {"status": "ok", "percent": 1, "resetsAt": "2026-12-21T00:00:00Z"},
            "monthly": {"status": "ok", "percent": 0, "resetsAt": "2027-01-17T04:40:00Z"}
        }});
        let q = parse(&body, Utc::now()).unwrap();
        let used: Vec<_> = q.windows.iter().map(|w| w.used_percent).collect();
        assert_eq!(used, [Some(3.0), Some(1.0), Some(0.0)]);
        assert!(q.windows[2].resets_at.is_some());
        assert_eq!(q.confidence, Confidence::Live);
    }

    #[test]
    fn a_body_without_windows_is_not_a_reading() {
        assert!(parse(&json!({"usage": {}}), Utc::now()).is_none());
        assert!(parse(&json!({}), Utc::now()).is_none());
    }
}
