//! One beat for the loops that look at a file or a table every second or two.
//!
//! Each loop used to sleep on its own, so five of them woke the processor at five different moments.
//! They now all wake on the same whole multiples of their period, counted from one start, and the
//! processor is woken once for the lot. That matters on a phone, where the bridge runs all day.

use std::sync::OnceLock;
use std::time::Duration;
use tokio::time::Instant;

/// Waits for the next whole multiple of `every`: more than nothing, and never more than `every`.
pub async fn beat(every: Duration) {
    static START: OnceLock<Instant> = OnceLock::new();
    let start = *START.get_or_init(Instant::now);
    let now = Instant::now();
    tokio::time::sleep_until(now + until_next(now.saturating_duration_since(start), every)).await;
}

/// How long after `since` the next multiple of `every` falls.
fn until_next(since: Duration, every: Duration) -> Duration {
    let every = every.as_nanos().max(1);
    let left = every - since.as_nanos() % every;
    Duration::from_nanos(u64::try_from(left).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn loops_with_different_periods_wake_together() {
        // Two loops that went to sleep at different moments meet on the same beat.
        assert_eq!(MS(2_300) + until_next(MS(2_300), MS(1_000)), MS(3_000));
        assert_eq!(MS(2_900) + until_next(MS(2_900), MS(1_000)), MS(3_000));
        // And every second beat of the short period is a beat of the long one.
        assert_eq!(MS(2_300) + until_next(MS(2_300), MS(2_000)), MS(4_000));
        assert_eq!(MS(3_100) + until_next(MS(3_100), MS(1_000)), MS(4_000));
    }

    #[test]
    fn a_beat_is_never_nothing_and_never_longer_than_its_period() {
        for since in [0, 1, 999, 1_000, 1_001, 1_999, 2_000] {
            let wait = until_next(MS(since), MS(1_000));
            assert!(
                wait > Duration::ZERO && wait <= MS(1_000),
                "{since}: {wait:?}"
            );
        }
        assert!(until_next(MS(5), Duration::ZERO) > Duration::ZERO);
    }
}
