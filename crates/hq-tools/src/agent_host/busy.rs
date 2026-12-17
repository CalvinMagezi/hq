//! When a computer is too busy to take another helper: the owner's thresholds
//! (`agent_host.spawn_limits.busy_*`) against what the host reports in `host.status` (`load`).

use hq_core::config::SpawnLimitsConfig;

use super::HostLoad;

/// Why a helper start on a machine with this `load` should wait, in a few plain words, or `None`.
/// A number the host did not report is never a reason: unknown is not busy.
pub fn busy_reason(limits: &SpawnLimitsConfig, load: &HostLoad) -> Option<String> {
    if !limits.hold_when_busy {
        return None;
    }
    if load.pressure.as_deref() == Some("critical") {
        return Some("its memory is under critical pressure".to_string());
    }
    if let Some(free) = load.memory_free_percent
        && free <= limits.busy_memory_free_percent
    {
        return Some(format!("only {free:.0}% of its memory is free"));
    }
    let per_core = load.load_1m? / load.cpus.max(1) as f64;
    (per_core >= limits.busy_load_per_core).then(|| {
        format!(
            "its load is {:.1} on {} core{}",
            load.load_1m.unwrap_or_default(),
            load.cpus.max(1),
            if load.cpus > 1 { "s" } else { "" }
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(l: Option<f64>, cpus: usize, free: Option<f64>, p: Option<&str>) -> HostLoad {
        HostLoad {
            load_1m: l,
            cpus,
            memory_free_percent: free,
            pressure: p.map(str::to_string),
        }
    }

    #[test]
    fn a_swamped_machine_waits_and_a_busy_but_coping_one_does_not() {
        let lim = SpawnLimitsConfig::default();
        assert!(busy_reason(&lim, &load(Some(12.0), 8, Some(40.0), None)).is_none());
        assert!(
            busy_reason(&lim, &load(Some(20.0), 8, Some(40.0), None))
                .unwrap()
                .contains("load is 20.0 on 8 cores")
        );
        assert!(
            busy_reason(&lim, &load(Some(1.0), 8, Some(5.0), None))
                .unwrap()
                .contains("5% of its memory")
        );
        assert!(busy_reason(&lim, &load(None, 8, None, Some("critical"))).is_some());
        assert!(busy_reason(&lim, &load(None, 8, None, Some("warn"))).is_none());
    }

    #[test]
    fn what_the_host_did_not_say_is_not_busy_and_the_switch_turns_it_off() {
        let lim = SpawnLimitsConfig::default();
        assert!(busy_reason(&lim, &HostLoad::default()).is_none());
        let off = SpawnLimitsConfig {
            hold_when_busy: false,
            ..SpawnLimitsConfig::default()
        };
        assert!(busy_reason(&off, &load(Some(99.0), 2, Some(1.0), Some("critical"))).is_none());
    }
}
