//! How busy this machine is: the one-minute load, the cores, and the memory left. Read on the
//! machine HQ would start helpers on, reported in `host.status`, so HQ can hold a start while a
//! build or other helpers have the machine on its knees instead of piling on. Numbers only; every
//! process call is bounded and a reader that cannot tell says nothing (never zero).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

/// A reading is reused this long, so a burst of starts reads the machine once.
const CACHE_TTL: Duration = Duration::from_secs(10);
const CMD_TIMEOUT: Duration = Duration::from_secs(3);
const OUTPUT_CAP: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Load {
    /// One-minute load average. `None` when the machine does not say.
    pub load_1m: Option<f64>,
    pub cpus: usize,
    /// Memory a program could still get, as a percent of all (Linux `MemAvailable`, macOS
    /// `memory_pressure`'s free percentage). `None` when the machine does not say.
    pub memory_free_percent: Option<f64>,
    /// macOS memory pressure: `normal`, `warn` or `critical`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pressure: Option<&'static str>,
}

/// The first number of `/proc/loadavg` (`0.52 0.58 0.59 1/467 12345`).
pub(crate) fn parse_proc_loadavg(text: &str) -> Option<f64> {
    text.split_whitespace().next()?.parse().ok()
}

/// The first number of `sysctl -n vm.loadavg` (`{ 1.82 1.95 2.10 }`).
pub(crate) fn parse_sysctl_loadavg(text: &str) -> Option<f64> {
    text.trim()
        .trim_start_matches('{')
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// `MemAvailable` over `MemTotal` of `/proc/meminfo`, in percent.
pub(crate) fn parse_meminfo(text: &str) -> Option<f64> {
    let kb = |key: &str| -> Option<f64> {
        text.lines()
            .find_map(|l| l.strip_prefix(key))?
            .trim_start_matches(':')
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    };
    let (avail, total) = (kb("MemAvailable")?, kb("MemTotal")?);
    (total > 0.0).then(|| (avail / total * 100.0).clamp(0.0, 100.0))
}

/// The free percentage in `memory_pressure`'s text (`System-wide memory free percentage: 41%`).
pub(crate) fn parse_memory_pressure(text: &str) -> Option<f64> {
    text.lines()
        .find(|l| l.contains("memory free percentage"))?
        .rsplit(':')
        .next()?
        .trim()
        .trim_end_matches('%')
        .parse()
        .ok()
}

/// macOS `kern.memorystatus_vm_pressure_level`: 1 normal, 2 warn, 4 critical.
pub(crate) fn parse_pressure_level(text: &str) -> Option<&'static str> {
    match text.trim() {
        "1" => Some("normal"),
        "2" => Some("warn"),
        "4" => Some("critical"),
        _ => None,
    }
}

fn run(argv: &[&str]) -> Option<String> {
    let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    super::quota::run_capture(&argv, None, CMD_TIMEOUT, OUTPUT_CAP)
        .ok()
        .map(|c| c.stdout)
}

fn measure() -> Load {
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    if let Ok(proc) = std::fs::read_to_string("/proc/loadavg") {
        return Load {
            load_1m: parse_proc_loadavg(&proc),
            cpus,
            memory_free_percent: std::fs::read_to_string("/proc/meminfo")
                .ok()
                .as_deref()
                .and_then(parse_meminfo),
            pressure: None,
        };
    }
    Load {
        load_1m: run(&["sysctl", "-n", "vm.loadavg"])
            .as_deref()
            .and_then(parse_sysctl_loadavg),
        cpus,
        memory_free_percent: run(&["memory_pressure"])
            .as_deref()
            .and_then(parse_memory_pressure),
        pressure: run(&["sysctl", "-n", "kern.memorystatus_vm_pressure_level"])
            .as_deref()
            .and_then(parse_pressure_level),
    }
}

/// The machine's load now, from a short cache.
pub(crate) fn read() -> Load {
    static CACHE: Mutex<Option<(Instant, Load)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, load)) = cache.as_ref()
        && at.elapsed() < CACHE_TTL
    {
        return load.clone();
    }
    let load = measure();
    *cache = Some((Instant::now(), load.clone()));
    load
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_and_memory_are_read_from_each_platforms_own_text() {
        assert_eq!(
            parse_proc_loadavg("0.52 0.58 0.59 1/467 12345\n"),
            Some(0.52)
        );
        assert_eq!(parse_sysctl_loadavg("{ 1.82 1.95 2.10 }\n"), Some(1.82));
        let meminfo = "MemTotal:       16000000 kB\nMemFree:          200000 kB\nMemAvailable:    4000000 kB\n";
        assert_eq!(parse_meminfo(meminfo), Some(25.0));
        assert_eq!(
            parse_memory_pressure(
                "The system has 17179869184 bytes.\nSystem-wide memory free percentage: 41%\n"
            ),
            Some(41.0)
        );
        assert_eq!(parse_pressure_level("4\n"), Some("critical"));
        assert_eq!(parse_pressure_level("1"), Some("normal"));
    }

    #[test]
    fn text_that_is_not_a_reading_is_nothing_never_zero() {
        assert_eq!(parse_proc_loadavg(""), None);
        assert_eq!(parse_sysctl_loadavg("sysctl: unknown oid"), None);
        assert_eq!(parse_meminfo("MemTotal: 0 kB\nMemAvailable: 0 kB\n"), None);
        assert_eq!(parse_memory_pressure("no such line"), None);
        assert_eq!(parse_pressure_level("9"), None);
    }

    #[test]
    fn this_machine_reports_at_least_its_cores() {
        let l = read();
        assert!(l.cpus >= 1);
    }
}
