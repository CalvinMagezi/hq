//! Whether a lane may start new work, from its stored reading. Pure: no clock, no I/O, no host.
//!
//! The gate only ever reads what the sampler stored. It never asks a host or a vendor, so a
//! spawn does not wait on a login, and an unknown or missing reading never blocks anything.

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use hq_core::config::{AgentHostConfig, QuotaConfig};
use hq_core::quota::{Confidence, QuotaWindow};
use hq_db::lane_quota_samples::Sample;
use serde_json::{Value, json};

/// A reading older than this many sampling intervals is too old to refuse a start on.
const STALE_AFTER_INTERVALS: i64 = 2;

/// The lane name the readers use for a built-in harness, or `None` when it has no reader.
fn lane_of_kind(kind: &str) -> Option<&'static str> {
    match kind {
        "claude-code" | "claude" => Some("claude"),
        "github-copilot" | "copilot" => Some("copilot"),
        "antigravity" | "agy" => Some("agy"),
        "codex" => Some("codex"),
        "cursor" => Some("cursor"),
        _ => None,
    }
}

/// The `CODEX_HOME` a Codex profile launches with: its own login, so its own seat.
pub fn own_codex_home(p: &hq_core::config::HarnessProfileConfig) -> Option<&str> {
    p.env
        .get("CODEX_HOME")
        .map(String::as_str)
        .filter(|v| !v.is_empty())
}

/// The quota lane a harness name or profile draws on. A profile with its own `quota.command`,
/// a Claude profile with its own `CLAUDE_CONFIG_DIR` or a Codex profile with its own `CODEX_HOME` is its own lane; any other profile shares
/// its base's login. `None` means HQ has no reading for it and never gates it.
pub fn lane_for(cfg: &AgentHostConfig, harness: &str) -> Option<String> {
    let profile = cfg.harness_profiles.get(harness).or_else(|| {
        cfg.harness_profiles
            .get(crate::harness_alias::canonical_name(harness))
    });
    match profile {
        Some(p) if p.quota.is_some() => Some(harness.to_string()),
        Some(p)
            if lane_of_kind(&p.base) == Some("claude")
                && p.env
                    .get("CLAUDE_CONFIG_DIR")
                    .is_some_and(|v| !v.is_empty()) =>
        {
            Some(harness.to_string())
        }
        Some(p) if lane_of_kind(&p.base) == Some("codex") && own_codex_home(p).is_some() => {
            Some(harness.to_string())
        }
        Some(p) => lane_of_kind(&p.base).map(str::to_string),
        None => lane_of_kind(harness).map(str::to_string),
    }
}

/// The profiles that are extra seats of the built-in agent `entry`: they run on a login of their
/// own (`lane_for` gives them a lane of their own) and are routed to by HQ itself. A Codex seat
/// (`CODEX_HOME`) is, unless `auto_route: false`. A Claude profile or one with its own `quota`
/// command is only when `auto_route: true`, because such profiles may be another person's or
/// employer's account that the owner set up to be named, never to be picked for them.
/// Empty for a name that is not a built-in agent. Alphabetical, so the order never changes between
/// two picks.
pub fn seats_of(cfg: &AgentHostConfig, entry: &str) -> Vec<String> {
    let Some(kind) = lane_of_kind(entry) else {
        return Vec::new();
    };
    cfg.harness_profiles
        .iter()
        .filter(|(name, p)| {
            name.as_str() != entry
                && p.auto_route.unwrap_or_else(|| own_codex_home(p).is_some())
                && lane_of_kind(&p.base) == Some(kind)
                && lane_for(cfg, name).as_deref() == Some(name.as_str())
        })
        .map(|(name, _)| name.clone())
        .collect()
}

/// The worst window of a lane, as the gate saw it.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub lane: String,
    pub window: String,
    pub used_percent: f64,
    pub resets_at: Option<DateTime<Utc>>,
    /// The reading is older than the gate trusts, so it warns and never blocks.
    pub stale: bool,
}

impl Notice {
    /// The text a fallback gives as its reason.
    pub fn reason(&self) -> String {
        let until = self
            .resets_at
            .map(|r| r.to_rfc3339_opts(SecondsFormat::Secs, true))
            .unwrap_or_else(|| "its next reset".to_string());
        format!(
            "quota: {} at {:.0}% until {until}",
            self.window, self.used_percent
        )
    }

    pub fn to_json(&self) -> Value {
        json!({
            "lane": self.lane,
            "window": self.window,
            "used_percent": self.used_percent,
            "resets_at": self.resets_at,
            "stale": self.stale,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Clear,
    Warn(Notice),
    Block(Notice),
}

impl Verdict {
    pub fn is_block(&self) -> bool {
        matches!(self, Verdict::Block(_))
    }

    /// The notice a start on this lane carries, if it has one.
    pub fn notice(&self) -> Option<&Notice> {
        match self {
            Verdict::Clear => None,
            Verdict::Warn(n) | Verdict::Block(n) => Some(n),
        }
    }
}

/// The window with the highest used percent that has not reset yet.
fn worst_window(windows: &[QuotaWindow], now: DateTime<Utc>) -> Option<(&QuotaWindow, f64)> {
    windows
        .iter()
        .filter(|w| w.resets_at.is_none_or(|r| r > now))
        .filter_map(|w| Some((w, w.used_percent?)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// The unexpired windows of each model pool a lane meters, each with the limits that cover the
/// whole lane. A lane with no pools is one group. A pool whose windows have all expired has
/// reset, so it counts as unused.
fn pools(windows: &[QuotaWindow], now: DateTime<Utc>) -> Vec<Vec<QuotaWindow>> {
    let live = |w: &QuotaWindow| w.resets_at.is_none_or(|r| r > now);
    let mut names: Vec<&str> = windows.iter().filter_map(|w| w.pool.as_deref()).collect();
    names.sort_unstable();
    names.dedup();
    let of = |name: Option<&str>| -> Vec<QuotaWindow> {
        let mut group: Vec<QuotaWindow> = windows
            .iter()
            .filter(|w| live(w) && (w.pool.is_none() || w.pool.as_deref() == name))
            .cloned()
            .collect();
        let own = || {
            windows
                .iter()
                .filter(|w| name.is_some() && w.pool.as_deref() == name)
        };
        if !own().any(live)
            && let Some(reset) = own().find(|w| w.used_percent.is_some())
        {
            group.push(QuotaWindow {
                used_percent: Some(0.0),
                remaining: None,
                resets_at: None,
                ..reset.clone()
            });
        }
        group
    };
    match names.is_empty() {
        true => vec![of(None)],
        false => names.into_iter().map(|n| of(Some(n))).collect(),
    }
}

/// The worst window of the healthiest pool: one spent pool does not close a lane whose other
/// pool still has room.
fn lane_window(windows: &[QuotaWindow], now: DateTime<Utc>) -> Option<(QuotaWindow, f64)> {
    pools(windows, now)
        .iter()
        .filter_map(|p| worst_window(p, now).map(|(w, used)| (w.clone(), used)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// The use of the healthiest pool's worst window, from a fresh live reading of `lane` on `host`.
fn fresh_used(
    cfg: &QuotaConfig,
    stored: &[Sample],
    host: &str,
    lane: &str,
    now: DateTime<Utc>,
) -> Option<f64> {
    let max_age = Duration::minutes(cfg.interval_minutes.max(1) as i64 * STALE_AFTER_INTERVALS);
    if !cfg.lane_enabled(lane) {
        return None;
    }
    stored
        .iter()
        .find(|s| s.host == host && s.quota.lane == lane)
        .filter(|s| s.quota.confidence == Confidence::Live)
        .filter(|s| now - s.quota.observed_at <= max_age)
        .and_then(|s| lane_window(&s.quota.windows, now))
        .map(|(_, used)| used)
}

/// Whether a fresh live reading of `lane` on `host` shows room below the block line.
pub fn verified(
    cfg: &QuotaConfig,
    stored: &[Sample],
    host: &str,
    lane: &str,
    now: DateTime<Utc>,
) -> bool {
    fresh_used(cfg, stored, host, lane, now).is_some_and(|used| used < cfg.block_percent)
}

/// How much allowance is left, 0 to 100, from a fresh live reading that shows room below the
/// block line: 100 minus the use of the window closest to its limit. `None` for a stale, missing
/// or unknown reading, so a guess never ranks a lane.
pub fn remaining_pct(
    cfg: &QuotaConfig,
    stored: &[Sample],
    host: &str,
    lane: &str,
    now: DateTime<Utc>,
) -> Option<u8> {
    let used = fresh_used(cfg, stored, host, lane, now).filter(|u| *u < cfg.block_percent)?;
    Some((100.0 - used).round().clamp(0.0, 100.0) as u8)
}

/// What a helper's quota ring shows: the lane's allowance left, from the newest reading.
#[derive(Debug, Clone, PartialEq)]
pub struct Ring {
    /// Allowance left in the lane's limiting window, 0 to 100.
    pub remaining_pct: u8,
    /// The window it is counted in (`5 hour`, `week`).
    pub window: String,
    pub resets_at: Option<DateTime<Utc>>,
    /// False when the reading is old or only a guess: the ring is the last known state.
    pub fresh: bool,
}

/// The newest reading of `lane` on `host` as one ring, whether or not it is fresh. `None` when HQ
/// has never read the lane or the reading carries no percentage.
pub fn ring(
    cfg: &QuotaConfig,
    stored: &[Sample],
    host: &str,
    lane: &str,
    now: DateTime<Utc>,
) -> Option<Ring> {
    if !cfg.lane_enabled(lane) {
        return None;
    }
    let q = &stored
        .iter()
        .find(|s| s.host == host && s.quota.lane == lane)?
        .quota;
    let (window, used) = lane_window(&q.windows, now)?;
    let max_age = Duration::minutes(cfg.interval_minutes.max(1) as i64 * STALE_AFTER_INTERVALS);
    Some(Ring {
        remaining_pct: (100.0 - used).round().clamp(0.0, 100.0) as u8,
        window: window.label,
        resets_at: window.resets_at,
        fresh: q.confidence == Confidence::Live && now - q.observed_at <= max_age,
    })
}

/// Hours before a weekly or monthly allowance resets in which unused room counts as about to be lost.
pub const EXPIRY_HOURS: i64 = 36;
/// Below this much unused room (percent) a window about to reset is not worth steering work for.
pub const EXPIRING_MIN_PCT: f64 = 20.0;

/// How much allowance the lane will lose unused, 0 to 100, from a fresh live reading: the room left
/// in a weekly, monthly, credit or dollar window that resets within [`EXPIRY_HOURS`], when the lane
/// can still use it (no other window of the pool is nearly full). `None` when nothing worth using
/// is about to lapse, and for a stale, missing or unknown reading, so a guess never steers work.
/// A start that has a choice goes to such a lane first: unused allowance cannot be kept.
pub fn expiring_room(
    cfg: &QuotaConfig,
    stored: &[Sample],
    host: &str,
    lane: &str,
    now: DateTime<Utc>,
) -> Option<u8> {
    use hq_core::quota::WindowKind;
    if !cfg.lane_enabled(lane) {
        return None;
    }
    let q = &stored
        .iter()
        .find(|s| s.host == host && s.quota.lane == lane)?
        .quota;
    let max_age = Duration::minutes(cfg.interval_minutes.max(1) as i64 * STALE_AFTER_INTERVALS);
    if q.confidence != Confidence::Live || now - q.observed_at > max_age {
        return None;
    }
    let soon = now + Duration::hours(EXPIRY_HOURS);
    let lapses = |w: &QuotaWindow| {
        !matches!(w.kind, WindowKind::FiveHour) && w.resets_at.is_some_and(|r| r > now && r <= soon)
    };
    // The healthiest pool speaks for the lane, as it does for every other reading.
    pools(&q.windows, now)
        .iter()
        .filter_map(|pool| {
            let (_, worst_used) = worst_window(pool, now)?;
            if worst_used >= cfg.block_percent {
                return None;
            }
            let unused = pool
                .iter()
                .filter(|w| lapses(w))
                .filter_map(|w| w.used_percent)
                .map(|used| 100.0 - used)
                .fold(f64::NEG_INFINITY, f64::max);
            // What can be spent is bounded by the busiest window of the pool.
            let room = unused.min(100.0 - worst_used);
            (room >= EXPIRING_MIN_PCT).then_some(room)
        })
        .max_by(f64::total_cmp)
        .map(|room| room.round().clamp(0.0, 100.0) as u8)
}

/// A lane that is on course to run out before its allowance resets, from a fresh reading.
#[derive(Debug, Clone, PartialEq)]
pub struct Pressure {
    pub window: String,
    pub used_percent: f64,
    /// Use at the reset if it goes on at the rate so far.
    pub projected_percent: f64,
}

impl Pressure {
    /// One short phrase for a reason line: `week at 40%, heading for 140%`.
    pub fn words(&self) -> String {
        format!(
            "{} at {:.0}%, heading for {:.0}%",
            self.window, self.used_percent, self.projected_percent
        )
    }
}

/// Whether the fresh reading of `lane` on `host` says its allowance runs out before it resets, so
/// a start that has another choice can go there first. A budget window (week, month, credits,
/// dollars) counts when its projected use reaches the warn line; a short burst window (five
/// hours) only when already at the warn line, since using it fast is what it is for. A stale,
/// missing or unknown reading is no pressure: nothing is guessed from old numbers.
pub fn pressure(
    cfg: &QuotaConfig,
    stored: &[Sample],
    host: &str,
    lane: &str,
    now: DateTime<Utc>,
) -> Option<Pressure> {
    use crate::lane_pace as pace;
    use hq_core::quota::WindowKind;
    if !cfg.lane_enabled(lane) {
        return None;
    }
    let q = &stored
        .iter()
        .find(|s| s.host == host && s.quota.lane == lane)?
        .quota;
    let max_age = Duration::minutes(cfg.interval_minutes.max(1) as i64 * STALE_AFTER_INTERVALS);
    if q.confidence != Confidence::Live || now - q.observed_at > max_age {
        return None;
    }
    let of_window = |w: &QuotaWindow| {
        let used = w.used_percent?;
        let projected = if w.kind == WindowKind::FiveHour {
            used
        } else {
            pace::pace(w, q.observed_at, cfg.warn_percent, cfg.block_percent)
                .map_or(used, |p| p.projected_percent.max(used))
        };
        (projected >= cfg.warn_percent).then(|| Pressure {
            window: w.label.clone(),
            used_percent: used,
            projected_percent: projected,
        })
    };
    // Pressed only when every pool is: the least pressed one speaks for the lane.
    pools(&q.windows, now)
        .iter()
        .map(|pool| {
            pool.iter()
                .filter_map(of_window)
                .max_by(|a, b| a.projected_percent.total_cmp(&b.projected_percent))
        })
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .min_by(|a, b| a.projected_percent.total_cmp(&b.projected_percent))
}

/// What the stored reading of `lane` on `host` says about starting work there.
pub fn check(
    cfg: &QuotaConfig,
    stored: &[Sample],
    host: &str,
    lane: &str,
    now: DateTime<Utc>,
) -> Verdict {
    if !cfg.lane_enabled(lane) {
        return Verdict::Clear;
    }
    let Some(sample) = stored
        .iter()
        .find(|s| s.host == host && s.quota.lane == lane)
    else {
        return Verdict::Clear;
    };
    let q = &sample.quota;
    if q.confidence == Confidence::Unknown {
        return Verdict::Clear;
    }
    let Some((window, used)) = lane_window(&q.windows, now) else {
        return Verdict::Clear;
    };
    let max_age = Duration::minutes(cfg.interval_minutes.max(1) as i64 * STALE_AFTER_INTERVALS);
    let stale = q.confidence == Confidence::Stale || now - q.observed_at > max_age;
    let notice = Notice {
        lane: lane.to_string(),
        window: window.label.clone(),
        used_percent: used,
        resets_at: window.resets_at,
        stale,
    };
    if used >= cfg.block_percent && !stale {
        Verdict::Block(notice)
    } else if used >= cfg.warn_percent {
        Verdict::Warn(notice)
    } else {
        Verdict::Clear
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::quota::{LaneQuota, QuotaSource, WindowKind};

    fn sample(pools: &[(Option<&str>, f64)], now: DateTime<Utc>) -> Vec<Sample> {
        let windows = pools
            .iter()
            .map(|(pool, used)| QuotaWindow {
                pool: pool.map(str::to_string),
                label: format!("{} week", pool.unwrap_or("all")),
                kind: WindowKind::Weekly,
                used_percent: Some(*used),
                remaining: None,
                resets_at: Some(now + Duration::days(1)),
            })
            .collect();
        vec![Sample {
            host: "laptop".into(),
            quota: LaneQuota {
                lane: "agy".into(),
                account: None,
                windows,
                source: QuotaSource::Cli,
                observed_at: now,
                confidence: Confidence::Live,
                reason: None,
            },
        }]
    }

    #[test]
    fn one_spent_pool_leaves_the_lane_open_and_all_spent_pools_close_it() {
        let (cfg, now) = (QuotaConfig::default(), Utc::now());
        let one = sample(&[(Some("claude"), 99.0), (Some("gemini"), 10.0)], now);
        assert_eq!(check(&cfg, &one, "laptop", "agy", now), Verdict::Clear);
        assert_eq!(pressure(&cfg, &one, "laptop", "agy", now), None);
        assert!(verified(&cfg, &one, "laptop", "agy", now));
        for spent in [
            sample(&[(Some("claude"), 99.0), (Some("gemini"), 98.0)], now),
            // A limit on the whole account covers every pool.
            sample(&[(None, 99.0), (Some("gemini"), 10.0)], now),
        ] {
            assert!(check(&cfg, &spent, "laptop", "agy", now).is_block());
            assert!(pressure(&cfg, &spent, "laptop", "agy", now).is_some());
            assert!(!verified(&cfg, &spent, "laptop", "agy", now));
        }
    }

    #[test]
    fn the_ring_shows_the_last_reading_and_says_when_it_is_old() {
        let (cfg, now) = (QuotaConfig::default(), Utc::now());
        let s = sample(&[(None, 30.0)], now);
        let r = ring(&cfg, &s, "laptop", "agy", now).unwrap();
        assert_eq!((r.remaining_pct, r.fresh), (70, true));
        assert_eq!(r.window, "all week");
        let later = now + Duration::days(3);
        let mut old = sample(&[(None, 30.0)], now);
        old[0].quota.windows[0].resets_at = Some(later + Duration::days(1));
        let r = ring(&cfg, &old, "laptop", "agy", later).unwrap();
        assert!(!r.fresh, "a reading days old is only the last known state");
        assert!(ring(&cfg, &s, "laptop", "other", now).is_none());
    }

    #[test]
    fn room_in_a_window_about_to_reset_is_expiring_and_only_from_a_fresh_reading() {
        let (cfg, now) = (QuotaConfig::default(), Utc::now());
        let mut s = sample(&[(None, 30.0)], now);
        // Resets in a day with 70% unused: about to be lost.
        assert_eq!(expiring_room(&cfg, &s, "laptop", "agy", now), Some(70));
        // Resets in a week: not about to lapse.
        s[0].quota.windows[0].resets_at = Some(now + Duration::days(7));
        assert_eq!(expiring_room(&cfg, &s, "laptop", "agy", now), None);
        // A short burst window is for using fast, never counted.
        s[0].quota.windows[0].resets_at = Some(now + Duration::hours(2));
        s[0].quota.windows[0].kind = WindowKind::FiveHour;
        assert_eq!(expiring_room(&cfg, &s, "laptop", "agy", now), None);
        // Little room left is not worth steering work for.
        let low = sample(&[(None, 90.0)], now);
        assert_eq!(expiring_room(&cfg, &low, "laptop", "agy", now), None);
        // A reading that is not live guesses nothing.
        let mut guess = sample(&[(None, 30.0)], now);
        guess[0].quota.confidence = Confidence::Unknown;
        assert_eq!(expiring_room(&cfg, &guess, "laptop", "agy", now), None);
        // Room bounded by another window of the pool that is nearly full.
        let mut tight = sample(&[(None, 30.0)], now);
        tight[0].quota.windows.push(QuotaWindow {
            pool: None,
            label: "five hours".into(),
            kind: WindowKind::FiveHour,
            used_percent: Some(85.0),
            remaining: None,
            resets_at: Some(now + Duration::hours(1)),
        });
        assert_eq!(expiring_room(&cfg, &tight, "laptop", "agy", now), None);
    }

    #[test]
    fn a_pool_whose_window_has_reset_is_healthy() {
        let (cfg, now) = (QuotaConfig::default(), Utc::now());
        let mut s = sample(&[(Some("claude"), 99.0), (Some("gemini"), 99.0)], now);
        s[0].quota.windows[1].resets_at = Some(now - Duration::minutes(1));
        assert_eq!(check(&cfg, &s, "laptop", "agy", now), Verdict::Clear);
        assert_eq!(pressure(&cfg, &s, "laptop", "agy", now), None);
        assert!(verified(&cfg, &s, "laptop", "agy", now));
        // A spent limit on the whole account still covers the reset pool.
        s[0].quota.windows[0].pool = None;
        assert!(check(&cfg, &s, "laptop", "agy", now).is_block());
    }

    #[test]
    fn an_old_or_stale_reading_is_not_verified() {
        let (cfg, now) = (QuotaConfig::default(), Utc::now());
        let fresh = sample(&[(None, 10.0)], now);
        assert!(verified(&cfg, &fresh, "laptop", "agy", now));
        let age = cfg.interval_minutes.max(1) as i64 * STALE_AFTER_INTERVALS + 1;
        let mut old = fresh.clone();
        old[0].quota.observed_at = now - Duration::minutes(age);
        assert!(!verified(&cfg, &old, "laptop", "agy", now));
        let mut stale = fresh;
        stale[0].quota.confidence = Confidence::Stale;
        assert!(!verified(&cfg, &stale, "laptop", "agy", now));
    }

    #[test]
    fn what_is_left_comes_only_from_a_fresh_reading_with_room() {
        let (cfg, now) = (QuotaConfig::default(), Utc::now());
        let fresh = sample(&[(None, 15.0)], now);
        assert_eq!(remaining_pct(&cfg, &fresh, "laptop", "agy", now), Some(85));
        // The window closest to its limit speaks for the lane.
        let two = sample(&[(Some("claude"), 40.0), (Some("claude"), 70.0)], now);
        assert_eq!(remaining_pct(&cfg, &two, "laptop", "agy", now), Some(30));
        // No room, an old reading and another computer all say nothing.
        let spent = sample(&[(None, 99.0)], now);
        assert_eq!(remaining_pct(&cfg, &spent, "laptop", "agy", now), None);
        let age = cfg.interval_minutes.max(1) as i64 * STALE_AFTER_INTERVALS + 1;
        let mut old = fresh.clone();
        old[0].quota.observed_at = now - Duration::minutes(age);
        assert_eq!(remaining_pct(&cfg, &old, "laptop", "agy", now), None);
        assert_eq!(remaining_pct(&cfg, &fresh, "desktop", "agy", now), None);
    }
}
