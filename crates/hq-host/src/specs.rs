//! What this machine is: its system, hardware name, processor and memory, for the owner's list of
//! machines. Read once per run of the host, since none of it changes while it runs. Every command
//! is a fixed argument list with no shell, as in [`crate::facts`].

use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use hq_core::machine_facts::Specs;

const CMD_TIMEOUT: Duration = Duration::from_secs(4);
const OUTPUT_CAP: usize = 64 * 1024;

fn run(argv: &[&str]) -> Option<String> {
    let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    crate::quota::run_capture(&argv, None, CMD_TIMEOUT, OUTPUT_CAP)
        .ok()
        .map(|c| c.stdout.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn file(path: &str) -> Option<String> {
    std::fs::read_to_string(Path::new(path))
        .ok()
        .map(|s| {
            s.trim_matches(|c: char| c == '\0' || c.is_whitespace())
                .to_string()
        })
        .filter(|s| !s.is_empty())
}

/// `PRETTY_NAME` from an os-release file, else `NAME`.
pub(crate) fn parse_os_release(text: &str) -> Option<String> {
    let value = |key: &str| {
        text.lines().find_map(|l| {
            let v = l.strip_prefix(key)?.strip_prefix('=')?;
            let v = v.trim().trim_matches(|c| c == '"' || c == '\'');
            (!v.is_empty()).then(|| v.to_string())
        })
    };
    value("PRETTY_NAME").or_else(|| value("NAME"))
}

/// One `Key: value` line of a report such as `system_profiler`'s or `/proc/cpuinfo`.
pub(crate) fn parse_field(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        let v = v.trim();
        (k.trim() == key && !v.is_empty()).then(|| v.to_string())
    })
}

/// `/proc/meminfo`'s `MemTotal`, in bytes.
pub(crate) fn parse_mem_total(text: &str) -> Option<u64> {
    let kb: u64 = parse_field(text, "MemTotal")?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    kb.checked_mul(1024)
}

fn mac() -> Specs {
    let hardware = run(&[
        "system_profiler",
        "SPHardwareDataType",
        "-detailLevel",
        "mini",
    ]);
    Specs {
        os: run(&["sw_vers", "-productVersion"]).map(|v| format!("macOS {v}")),
        model: hardware
            .as_deref()
            .and_then(|t| parse_field(t, "Model Name"))
            .or_else(|| run(&["sysctl", "-n", "hw.model"])),
        chip: run(&["sysctl", "-n", "machdep.cpu.brand_string"]),
        memory_bytes: run(&["sysctl", "-n", "hw.memsize"]).and_then(|v| v.parse().ok()),
        arch: None,
    }
}

fn android() -> Specs {
    let prop = |name: &str| run(&["getprop", name]);
    Specs {
        os: prop("ro.build.version.release").map(|v| format!("Android {v}")),
        model: prop("ro.product.model"),
        chip: prop("ro.soc.model"),
        memory_bytes: file("/proc/meminfo").as_deref().and_then(parse_mem_total),
        arch: None,
    }
}

fn linux() -> Specs {
    let cpuinfo = file("/proc/cpuinfo");
    Specs {
        os: file("/etc/os-release")
            .or_else(|| file("/usr/lib/os-release"))
            .as_deref()
            .and_then(parse_os_release),
        model: file("/sys/devices/virtual/dmi/id/product_name")
            .filter(|m| hq_core::machine_facts::spec_text(m).is_some())
            .or_else(|| file("/proc/device-tree/model")),
        chip: cpuinfo
            .as_deref()
            .and_then(|t| parse_field(t, "model name")),
        memory_bytes: file("/proc/meminfo").as_deref().and_then(parse_mem_total),
        arch: None,
    }
}

/// This machine's specs.
pub(crate) fn read() -> Option<Specs> {
    static CACHE: OnceLock<Option<Specs>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let mut specs = if cfg!(target_os = "macos") {
                mac()
            } else if cfg!(target_os = "android") {
                android()
            } else {
                linux()
            };
            specs.arch = Some(std::env::consts::ARCH.to_string());
            specs.sanitized()
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_release_prefers_the_pretty_name() {
        let text = "NAME=\"Ubuntu\"\nPRETTY_NAME=\"Ubuntu 24.04 LTS\"\nID=ubuntu\n";
        assert_eq!(parse_os_release(text).as_deref(), Some("Ubuntu 24.04 LTS"));
        assert_eq!(parse_os_release("NAME=Arch\n").as_deref(), Some("Arch"));
        assert_eq!(parse_os_release("ID=x\n"), None);
    }

    #[test]
    fn a_report_line_is_read_by_its_key() {
        let mac = "Hardware:\n\n    Hardware Overview:\n\n      Model Name: MacBook Air\n      Chip: Apple M2\n";
        assert_eq!(
            parse_field(mac, "Model Name").as_deref(),
            Some("MacBook Air")
        );
        let cpu = "processor\t: 0\nmodel\t\t: 142\nmodel name\t: Intel(R) Core(TM) i5-8250U CPU\n";
        assert_eq!(
            parse_field(cpu, "model name").as_deref(),
            Some("Intel(R) Core(TM) i5-8250U CPU")
        );
        assert_eq!(parse_field(cpu, "Model Name"), None);
    }

    #[test]
    fn meminfo_total_is_bytes() {
        assert_eq!(
            parse_mem_total("MemTotal:       8000000 kB\nMemFree: 1 kB\n"),
            Some(8_192_000_000)
        );
        assert_eq!(parse_mem_total("MemFree: 1 kB\n"), None);
    }

    #[test]
    fn this_machine_says_something_about_itself() {
        let specs = read().expect("every machine has an architecture");
        assert!(specs.arch.is_some());
    }
}
