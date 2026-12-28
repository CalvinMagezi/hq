//! Spacing searches out. An agent asks for several things at once, and an engine that sees them
//! arrive together refuses the address for minutes.

use super::super::*;

/// Least time between two requests on one lane. Tests skip the wait.
const MIN_INTERVAL: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 1000 });

type Lane = std::sync::Arc<tokio::sync::Mutex<Option<Instant>>>;

static LANES: std::sync::LazyLock<Mutex<HashMap<&'static str, Lane>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// Hold the caller until the lane is free. Callers queue on the lane, so parallel searches go one
/// after another. A caller that gives up while waiting does not use up a turn.
pub(in crate::web) async fn wait(lane: &'static str) {
    wait_at_least(lane, MIN_INTERVAL).await;
}

async fn wait_at_least(lane: &'static str, interval: Duration) {
    let Some(lane) = LANES
        .lock()
        .ok()
        .map(|mut lanes| lanes.entry(lane).or_default().clone())
    else {
        return;
    };
    let mut last = lane.lock().await;
    if let Some(at) = *last {
        let left = interval.saturating_sub(at.elapsed());
        if !left.is_zero() {
            tokio::time::sleep(left).await;
        }
    }
    *last = Some(Instant::now());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn requests_on_one_lane_are_spaced_and_other_lanes_are_not_held_up() {
        let gap = Duration::from_millis(80);
        let started = Instant::now();
        tokio::join!(
            wait_at_least("test-a", gap),
            wait_at_least("test-a", gap),
            wait_at_least("test-a", gap),
        );
        assert!(started.elapsed() >= gap * 2);
        let other = Instant::now();
        wait_at_least("test-b", gap).await;
        assert!(other.elapsed() < gap);
    }
}
