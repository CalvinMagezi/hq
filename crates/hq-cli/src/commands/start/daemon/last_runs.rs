//! When the long tasks last ran, across restarts and sleep.
//!
//! Two things used to go wrong. Every task ran again at every start, whatever its interval, so a
//! phone that restarts HQ a few times a day scanned the whole vault and wrote the weekly digests
//! each time. And the scheduler's clock stands still while a device sleeps, so on a laptop or a
//! phone a daily task could take days to come round; the restarts hid that.
//!
//! Now a task of an hour or longer goes on from its saved last run, and time slept counts. It runs
//! at the start when it never ran, is overdue, or HQ or the settings that switch tasks on changed.
//! Shorter tasks are cheap and mostly watch something, so they all look once at the start.

use super::DaemonTask;
use chrono::{DateTime, Utc};
use hq_core::config::HqConfig;
use hq_daemon::task_state::TaskState;
use std::hash::{Hash, Hasher};
use std::time::Duration;
use tokio::time::Instant;
use tracing::info;

/// Tasks with at least this interval go on from their saved last run.
const LONG: Duration = Duration::from_secs(3600);
/// A wall clock this far ahead of the scheduler's means the device slept (or its clock was set).
const SLEPT: Duration = Duration::from_secs(30);

pub(super) fn is_long(task: &DaemonTask) -> bool {
    task.interval >= LONG
}

/// Moves each long task's next run to where its saved last run puts it, never earlier than its own
/// start delay. Returns how many are overdue by a whole interval.
pub(super) fn resume(
    tasks: &mut [DaemonTask],
    state: &mut TaskState,
    setup: String,
    now: Instant,
    wall: DateTime<Utc>,
) -> usize {
    let same_setup = state.setup.as_deref() == Some(setup.as_str());
    state.setup = Some(setup);
    let mut missed = 0;
    for task in tasks.iter_mut().filter(|t| is_long(t)) {
        let Some(age) = state.age(task.name, wall) else {
            continue;
        };
        if age > task.interval * 2 {
            missed += 1;
            let hours = (age - task.interval).as_secs_f64() / 3600.0;
            info!(task = %task.name, overdue_hours = format!("{hours:.1}"), "daemon: task missed while HQ was down, running it now");
        }
        if same_setup
            && let Some(last) = now.checked_sub(age)
            && last > task.last_run
        {
            task.last_run = last;
        }
    }
    missed
}

/// What decides whether a task has something to do: this build, and the settings that switch tasks
/// on and off. A digest switched on today must not wait a week because it "ran" yesterday, off.
pub(super) fn setup_of(config: &HqConfig) -> String {
    let settings = serde_json::to_string(&(
        &config.profile,
        &config.mobile,
        &config.daemon,
        &config.dream,
        &config.disk_watchdog,
        &config.inbox,
        &config.backup,
        &config.suite,
        &config.usage_ledger,
        &config.tasks,
    ))
    .unwrap_or_default();
    // Only ever compared with the last start's: a changed hash costs one extra run.
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    crate::commands::update::VERSION.hash(&mut hasher);
    crate::commands::update::BUILD_TIME.hash(&mut hasher);
    settings.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Notices time the scheduler's clock did not see.
pub(super) struct SleepClock {
    now: Instant,
    wall: DateTime<Utc>,
}

impl SleepClock {
    pub(super) fn start() -> Self {
        Self {
            now: Instant::now(),
            wall: Utc::now(),
        }
    }

    /// Brings the tasks forward by the time slept since the last call, so what fell due in the
    /// meantime is due now.
    pub(super) fn catch_up(&mut self, tasks: &mut [DaemonTask]) {
        self.catch_up_at(tasks, Instant::now(), Utc::now());
    }

    fn catch_up_at(&mut self, tasks: &mut [DaemonTask], now: Instant, wall: DateTime<Utc>) {
        let ran = now.saturating_duration_since(self.now);
        // A clock set back counts as no time, not as time to wait again.
        let passed = (wall - self.wall).to_std().unwrap_or_default();
        (self.now, self.wall) = (now, wall);
        let slept = passed.saturating_sub(ran);
        if slept < SLEPT {
            return;
        }
        for task in tasks {
            // Past this task's own interval there is nothing more to bring forward.
            if let Some(last) = task.last_run.checked_sub(slept.min(task.interval)) {
                task.last_run = last;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);
    const DAY: Duration = Duration::from_secs(86400);

    fn ago(wall: DateTime<Utc>, by: Duration) -> DateTime<Utc> {
        wall - chrono::Duration::from_std(by).unwrap()
    }

    fn task(name: &'static str, interval: Duration) -> DaemonTask {
        DaemonTask::new(name, interval, Duration::from_secs(5))
    }

    /// A state where each named task last ran that long before `wall`, saved by setup "a".
    fn state(wall: DateTime<Utc>, runs: &[(&str, Duration)]) -> TaskState {
        TaskState {
            last_run: runs
                .iter()
                .map(|(name, by)| (name.to_string(), ago(wall, *by)))
                .collect(),
            setup: Some("a".into()),
            ..Default::default()
        }
    }

    #[test]
    fn a_restart_runs_only_the_long_tasks_that_are_due() {
        let (now, wall) = (Instant::now(), Utc::now());
        let mut tasks = [
            task("daily-done", DAY),
            task("daily-due", DAY),
            task("weekly-missed", 7 * DAY),
            task("never-ran", DAY),
            task("minute", Duration::from_secs(60)),
        ];
        let mut saved = state(
            wall,
            &[
                ("daily-done", 2 * HOUR),
                ("daily-due", 25 * HOUR),
                ("weekly-missed", 20 * DAY),
                ("minute", Duration::from_secs(1)),
            ],
        );
        let missed = resume(&mut tasks, &mut saved, "a".into(), now, wall);
        assert_eq!(missed, 1);
        let due: Vec<_> = tasks
            .iter()
            .filter(|t| t.is_due(now))
            .map(|t| t.name)
            .collect();
        assert_eq!(due, ["daily-due", "weekly-missed", "never-ran", "minute"]);
        assert!(!tasks[0].is_due(now + 21 * HOUR));
        assert!(tasks[0].is_due(now + 22 * HOUR), "24 hours after it ran");
    }

    #[test]
    fn a_new_build_or_a_changed_setting_runs_them_once_more() {
        let (now, wall) = (Instant::now(), Utc::now());
        let mut saved = state(wall, &[("daily", HOUR)]);
        let mut tasks = [task("daily", DAY)];
        resume(&mut tasks, &mut saved, "b".into(), now, wall);
        assert!(tasks[0].is_due(now));
        let mut tasks = [task("daily", DAY)];
        resume(&mut tasks, &mut saved, "b".into(), now, wall);
        assert!(!tasks[0].is_due(now), "only at the first start after it");
    }

    #[test]
    fn a_run_saved_in_the_future_waits_one_interval_at_most() {
        let (now, wall) = (Instant::now(), Utc::now());
        let mut saved = state(wall, &[]);
        saved
            .last_run
            .insert("daily".into(), wall + chrono::Duration::days(400));
        let mut tasks = [task("daily", DAY)];
        resume(&mut tasks, &mut saved, "a".into(), now, wall);
        assert!(!tasks[0].is_due(now));
        assert!(tasks[0].is_due(now + DAY));
    }

    #[test]
    fn a_start_delay_still_holds_for_an_overdue_task() {
        let (now, wall) = (Instant::now(), Utc::now());
        let mut saved = state(wall, &[("tidy", 3 * DAY)]);
        let mut tasks = [DaemonTask::delayed("tidy", DAY, HOUR)];
        resume(&mut tasks, &mut saved, "a".into(), now, wall);
        assert!(!tasks[0].is_due(now));
        assert!(tasks[0].is_due(now + HOUR));
    }

    #[test]
    fn time_slept_counts_and_a_clock_set_back_does_not() {
        let (now, wall) = (Instant::now(), Utc::now());
        let mut clock = SleepClock { now, wall };
        let mut tasks = [task("daily", DAY)];
        tasks[0].last_run = now;

        // An hour awake is an hour on both clocks.
        clock.catch_up_at(&mut tasks, now + HOUR, wall + chrono::Duration::hours(1));
        assert_eq!(tasks[0].last_run, now);
        // A minute awake while the clock on the wall moved 23 hours: the day is over.
        let later = now + HOUR + Duration::from_secs(60);
        clock.catch_up_at(&mut tasks, later, wall + chrono::Duration::hours(24));
        assert!(tasks[0].is_due(later));

        tasks[0].last_run = later;
        clock.catch_up_at(&mut tasks, later, wall);
        assert_eq!(tasks[0].last_run, later);
    }

    /// The settings are written the same way at every start, or every start would look new.
    #[test]
    fn the_same_settings_are_the_same_setup() {
        let config = HqConfig::default();
        assert_eq!(setup_of(&config), setup_of(&config.clone()));
        let mut other = config.clone();
        other.daemon.scorecard = !other.daemon.scorecard;
        assert_ne!(setup_of(&config), setup_of(&other));
    }
}
