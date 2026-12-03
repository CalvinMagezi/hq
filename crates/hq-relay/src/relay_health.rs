//! Telling the truth about a chat relay: how long it has been down, whether to say so, and how
//! `hq doctor` reads the status file the relay writes.
//!
//! The status file (`_system/relay-status/<platform>.json`) is written by the relay itself.
//! A relay that keeps a heartbeat (Telegram) also writes `fresh_for_secs`: the file is only
//! believed while it is younger than that, so a relay that died without writing anything stops
//! reading as "connected" by itself. A relay without a heartbeat (Discord) is read as written.

use serde::Deserialize;
use std::path::Path;
use std::time::Duration;

/// How often a running relay proves it can still reach its chat service.
pub const HEARTBEAT_SECS: u64 = 60;
/// A `connected` status older than this has no heartbeat behind it: five missed beats.
pub const CONNECTED_FRESH_SECS: u64 = 300;
/// An `error` status is re-written on every retry, at most [`MAX_RESTART_DELAY_SECS`] apart.
pub const ERROR_FRESH_SECS: u64 = 900;
/// Down this long before the owner's inbox hears about it, so a blip stays quiet.
pub const NOTIFY_AFTER_SECS: i64 = 300;
const MAX_RESTART_DELAY_SECS: u64 = 300;
const FIRST_RESTART_DELAY_SECS: u64 = 5;

/// Wait before restart number `failures` (1 for the first): 5s, doubling to a 5 minute cap.
pub fn restart_delay(failures: u32) -> Duration {
    let doublings = failures.saturating_sub(1).min(16);
    let secs = FIRST_RESTART_DELAY_SECS
        .saturating_mul(1u64 << doublings)
        .min(MAX_RESTART_DELAY_SECS);
    Duration::from_secs(secs)
}

/// Remembers when an outage began and whether the owner was told, so one outage is one notice.
#[derive(Debug, Default)]
pub struct Outage {
    since: Option<i64>,
    told: bool,
}

impl Outage {
    /// Records a failure at `now` (unix seconds). True exactly once per outage: the first time
    /// it has lasted [`NOTIFY_AFTER_SECS`].
    pub fn down(&mut self, now: i64) -> bool {
        let since = *self.since.get_or_insert(now);
        if self.told || now - since < NOTIFY_AFTER_SECS {
            return false;
        }
        self.told = true;
        true
    }

    /// Records that the relay works again. True when the owner had been told it was down.
    pub fn up(&mut self) -> bool {
        self.since = None;
        std::mem::take(&mut self.told)
    }

    /// When the current outage began, if one is open.
    pub fn since(&self) -> Option<i64> {
        self.since
    }
}

/// Replaces the bot token wherever an error message quotes it (a failed request names its URL,
/// and the token is part of that URL), so it never reaches a status file or the inbox.
pub fn redact(text: &str, token: &str) -> String {
    if token.is_empty() {
        return text.to_string();
    }
    text.replace(token, "<token>")
}

/// A relay's status file as read back.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct RelayStatus {
    pub status: String,
    pub last_seen: String,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub error_message: Option<String>,
    #[serde(default)]
    pub fresh_for_secs: Option<u64>,
}

/// Reads `platform`'s status file (`telegram` or `discord`); `None` when there is none.
pub fn read_relay_status(vault: &Path, platform: &str) -> Option<RelayStatus> {
    if !matches!(platform, "discord" | "telegram") {
        return None;
    }
    let path = vault
        .join("_system")
        .join("relay-status")
        .join(format!("{platform}.json"));
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// What a status file says about the relay right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Health {
    /// Nothing was ever written: the relay has not started on this machine.
    NeverStarted,
    /// Connected, and as recent as its heartbeat promises (or no heartbeat exists to check).
    Up { seen_secs_ago: i64 },
    /// It said it was connected, then stopped saying so: it is probably gone.
    Silent { seen_secs_ago: i64 },
    /// It reported a problem; the text says what.
    Down(String),
}

/// Reads a status file against the clock (`now` is unix seconds).
pub fn assess(status: Option<&RelayStatus>, now: i64) -> Health {
    let Some(s) = status else {
        return Health::NeverStarted;
    };
    let age = chrono::DateTime::parse_from_rfc3339(&s.last_seen)
        .map(|t| (now - t.timestamp()).max(0))
        .unwrap_or(i64::MAX);
    if s.status != "connected" {
        let why = s
            .error_message
            .as_deref()
            .or(s.detail.as_deref())
            .filter(|t| !t.is_empty())
            .unwrap_or(&s.status);
        return Health::Down(why.to_string());
    }
    match s.fresh_for_secs {
        Some(limit) if age > limit as i64 => Health::Silent { seen_secs_ago: age },
        _ => Health::Up { seen_secs_ago: age },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(status: &str, age: i64, fresh: Option<u64>, error: Option<&str>) -> RelayStatus {
        let seen = chrono::DateTime::from_timestamp(1_000_000 - age, 0)
            .unwrap()
            .to_rfc3339();
        RelayStatus {
            status: status.into(),
            last_seen: seen,
            detail: Some("bot online".into()),
            error_message: error.map(str::to_string),
            fresh_for_secs: fresh,
        }
    }

    #[test]
    fn restarts_back_off_to_a_cap() {
        let secs: Vec<u64> = (1..=9).map(|n| restart_delay(n).as_secs()).collect();
        assert_eq!(secs, [5, 10, 20, 40, 80, 160, 300, 300, 300]);
        assert_eq!(restart_delay(0).as_secs(), 5);
        assert_eq!(restart_delay(u32::MAX).as_secs(), 300);
    }

    #[test]
    fn an_outage_is_announced_once_after_a_few_minutes() {
        let mut o = Outage::default();
        assert!(!o.down(1000), "a blip is not announced");
        assert!(!o.down(1000 + NOTIFY_AFTER_SECS - 1));
        assert!(o.down(1000 + NOTIFY_AFTER_SECS));
        assert!(!o.down(1000 + NOTIFY_AFTER_SECS + 60), "only once");
        assert!(o.up(), "recovery knows the owner was told");
        assert!(!o.up());
        assert!(!o.down(5000), "a new outage starts its own clock");
        assert_eq!(o.since(), Some(5000));
    }

    #[test]
    fn a_blip_that_recovers_never_tells_anyone() {
        let mut o = Outage::default();
        assert!(!o.down(0));
        assert!(!o.up());
    }

    #[test]
    fn the_token_is_removed_from_error_text() {
        let text = "error sending request for url (https://api.telegram.org/bot123:abc/getMe)";
        let out = redact(text, "123:abc");
        assert!(!out.contains("123:abc"));
        assert!(out.contains("<token>"));
        assert_eq!(redact("plain", ""), "plain");
    }

    #[test]
    fn no_file_means_never_started() {
        assert_eq!(assess(None, 1_000_000), Health::NeverStarted);
    }

    #[test]
    fn a_recent_connected_status_is_up() {
        let s = status("connected", 30, Some(CONNECTED_FRESH_SECS), None);
        assert_eq!(
            assess(Some(&s), 1_000_000),
            Health::Up { seen_secs_ago: 30 }
        );
    }

    #[test]
    fn a_connected_status_that_stopped_updating_is_silent() {
        let s = status("connected", 3600, Some(CONNECTED_FRESH_SECS), None);
        assert_eq!(
            assess(Some(&s), 1_000_000),
            Health::Silent {
                seen_secs_ago: 3600
            }
        );
    }

    #[test]
    fn a_relay_without_a_heartbeat_is_read_as_written() {
        let s = status("connected", 86_400, None, None);
        assert!(matches!(assess(Some(&s), 1_000_000), Health::Up { .. }));
    }

    #[test]
    fn an_error_status_carries_its_reason() {
        let s = status("error", 10, Some(ERROR_FRESH_SECS), Some("token rejected"));
        assert_eq!(
            assess(Some(&s), 1_000_000),
            Health::Down("token rejected".into())
        );
        let stopped = status("stopped", 10, None, None);
        assert_eq!(
            assess(Some(&stopped), 1_000_000),
            Health::Down("bot online".into())
        );
    }

    #[test]
    fn an_unreadable_time_is_not_trusted() {
        let mut s = status("connected", 0, Some(CONNECTED_FRESH_SECS), None);
        s.last_seen = "yesterday".into();
        assert!(matches!(assess(Some(&s), 1_000_000), Health::Silent { .. }));
    }

    #[test]
    fn only_known_platforms_are_read() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_relay_status(dir.path(), "../etc").is_none());
        assert!(read_relay_status(dir.path(), "telegram").is_none());
    }

    #[test]
    fn a_written_file_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("_system/relay-status");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(
            p.join("telegram.json"),
            r#"{"status":"connected","last_seen":"2026-12-03T10:00:00+00:00","detail":null,"error_message":null,"fresh_for_secs":300}"#,
        )
        .unwrap();
        let s = read_relay_status(dir.path(), "telegram").unwrap();
        assert_eq!(s.fresh_for_secs, Some(300));
    }
}
