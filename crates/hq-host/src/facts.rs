//! `host.facts`: typed readings of this machine, for the machine registry.
//!
//! No caller-supplied text reaches a command. Every command here is a fixed argument list run with
//! no shell, no stdin, a short timeout and a capped output (`quota::run_capture`), so asking for
//! facts is never an approval. Each reader gives `None` when the machine does not say, and the
//! report leaves that field out: a missing reading is never a zero. Process names are the program
//! name only, never a command line.

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hq_core::machine_facts::{
    Disk, HqHost, MAX_DISKS, MAX_PROCESSES, MachineFacts, Memory, Network, NetworkKind, Power,
    Process, SCHEMA, Thermal,
};

/// A reading is reused this long, so a burst of asks reads the machine once.
const CACHE_TTL: Duration = Duration::from_secs(20);
const CMD_TIMEOUT: Duration = Duration::from_secs(4);
const OUTPUT_CAP: usize = 256 * 1024;

/// Programs worth knowing about on a machine HQ may start helpers on. Looked up on the host's own
/// search path (`programs::installed`), so this says what a pane could really run.
const PROGRAMS: &[&str] = &[
    "claude",
    "codex",
    "copilot",
    "gemini",
    "cursor-agent",
    "agy",
    "pi",
    "gh",
    "git",
    "cargo",
    "node",
    "bun",
    "docker",
];

fn run(argv: &[&str]) -> Option<String> {
    let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    crate::quota::run_capture(&argv, None, CMD_TIMEOUT, OUTPUT_CAP)
        .ok()
        .map(|c| c.stdout)
}

// ---- parsers (pure, so each platform's own text is tested without that platform) ----

/// `df -kP` lines: `Filesystem 1024-blocks Used Available Capacity Mounted on`. Only real block
/// devices count; the mount may hold spaces, so everything after the fifth column is the path.
pub(crate) fn parse_df(text: &str) -> Vec<Disk> {
    let mut out: Vec<Disk> = Vec::new();
    for line in text.lines().skip(1) {
        let mut it = line.split_whitespace();
        let (Some(fs), Some(total), Some(_used), Some(avail), Some(_cap)) =
            (it.next(), it.next(), it.next(), it.next(), it.next())
        else {
            continue;
        };
        let mount = it.collect::<Vec<_>>().join(" ");
        if !fs.starts_with("/dev/") || mount.is_empty() || skip_mount(&mount) {
            continue;
        }
        let (Ok(total), Ok(avail)) = (total.parse::<u64>(), avail.parse::<u64>()) else {
            continue;
        };
        if total == 0 || out.iter().any(|d| d.mount == mount) {
            continue;
        }
        out.push(Disk {
            mount,
            total_bytes: total.saturating_mul(1024),
            free_bytes: avail.saturating_mul(1024),
        });
    }
    out.sort_by_key(|d| std::cmp::Reverse(d.total_bytes));
    out.truncate(MAX_DISKS);
    out
}

/// macOS keeps a dozen small system volumes beside the data volume; only the data volume and
/// `/` are the owner's disk. Linux snap and container mounts are noise too.
fn skip_mount(mount: &str) -> bool {
    (mount.starts_with("/System/Volumes/") && mount != "/System/Volumes/Data")
        || mount.starts_with("/private/var/vm")
        || mount.starts_with("/snap/")
        || mount.starts_with("/var/lib/docker")
        || mount.starts_with("/boot")
}

/// `pmset -g batt`:
/// ```text
/// Now drawing from 'AC Power'
///  -InternalBattery-0 (id=1) 87%; charging; 1:23 remaining present: true
/// ```
pub(crate) fn parse_pmset_batt(text: &str) -> Option<Power> {
    let on_charger = text
        .lines()
        .find(|l| l.contains("drawing from"))
        .map(|l| l.contains("AC Power"));
    let battery_percent = text.lines().find_map(|l| {
        let (_, rest) = l.split_once('\t').or_else(|| l.split_once("  "))?;
        let pct = rest.trim().split_once('%')?.0.trim();
        pct.parse::<u8>().ok().filter(|p| *p <= 100)
    });
    (on_charger.is_some() || battery_percent.is_some()).then_some(Power {
        battery_percent,
        on_charger,
    })
}

/// A Linux `power_supply` folder's readings: batteries by `capacity`, mains by `online`.
pub(crate) fn power_from_sysfs(root: &Path) -> Option<Power> {
    let entries = std::fs::read_dir(root).ok()?;
    let mut battery: Option<u8> = None;
    let mut status: Option<String> = None;
    let mut mains: Option<bool> = None;
    for e in entries.flatten() {
        let p = e.path();
        let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        match kind.trim() {
            "Battery" => {
                battery = std::fs::read_to_string(p.join("capacity"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u8>().ok())
                    .filter(|c| *c <= 100);
                status = std::fs::read_to_string(p.join("status"))
                    .ok()
                    .map(|s| s.trim().to_string());
            }
            "Mains" | "USB" => {
                if let Some(on) = std::fs::read_to_string(p.join("online"))
                    .ok()
                    .map(|s| s.trim() == "1")
                {
                    mains = Some(mains.unwrap_or(false) || on);
                }
            }
            _ => {}
        }
    }
    let on_charger = mains.or_else(|| {
        status
            .as_deref()
            .map(|s| matches!(s, "Charging" | "Full" | "Not charging"))
    });
    (battery.is_some() || on_charger.is_some()).then_some(Power {
        battery_percent: battery,
        on_charger,
    })
}

/// `pmset -g therm`: `CPU_Speed_Limit = 80` means the machine is slowing itself down.
pub(crate) fn parse_pmset_therm(text: &str) -> Option<Thermal> {
    let limit: u32 = text
        .lines()
        .find(|l| l.contains("CPU_Speed_Limit"))?
        .rsplit('=')
        .next()?
        .trim()
        .parse()
        .ok()?;
    Some(Thermal {
        celsius: None,
        throttled: Some(limit < 100),
    })
}

/// The hottest `thermal_zone*/temp` (thousandths of a degree) under a Linux `thermal` folder.
pub(crate) fn thermal_from_sysfs(root: &Path) -> Option<Thermal> {
    let hottest = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("temp")).ok())
        .filter_map(|s| s.trim().parse::<i64>().ok())
        // A sensor that reads nothing real shows 0 or a huge placeholder.
        .filter(|t| (1..200_000).contains(t))
        .max()?;
    Some(Thermal {
        celsius: Some(hottest as f32 / 1000.0),
        throttled: None,
    })
}

/// The interface named on `/proc/net/route`'s default line (destination `00000000`).
pub(crate) fn parse_proc_route(text: &str) -> Option<String> {
    text.lines().skip(1).find_map(|l| {
        let mut it = l.split_whitespace();
        let iface = it.next()?;
        (it.next()? == "00000000").then(|| iface.to_string())
    })
}

/// `route -n get default`: the `interface: en0` line.
pub(crate) fn parse_route_get(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.trim().strip_prefix("interface:"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// `networksetup -listallhardwareports`: the device of the Wi-Fi port.
pub(crate) fn parse_wifi_device(text: &str) -> Option<String> {
    let mut wifi = false;
    for l in text.lines() {
        if let Some(port) = l.strip_prefix("Hardware Port:") {
            let port = port.trim();
            wifi = port.eq_ignore_ascii_case("Wi-Fi") || port.eq_ignore_ascii_case("AirPort");
        } else if wifi && let Some(dev) = l.strip_prefix("Device:") {
            return Some(dev.trim().to_string());
        }
    }
    None
}

/// What kind of link an interface is, by name. Cellular is the only kind said to be metered.
pub(crate) fn network_of(iface: &str, wifi_device: Option<&str>) -> Network {
    let kind = if wifi_device == Some(iface) || iface.starts_with("wl") || iface == "wlan0" {
        NetworkKind::Wifi
    } else if iface.starts_with("rmnet")
        || iface.starts_with("wwan")
        || iface.starts_with("ccmni")
        || iface.starts_with("pdp")
    {
        NetworkKind::Cellular
    } else if iface.starts_with("eth") || iface.starts_with("en") {
        NetworkKind::Ethernet
    } else {
        NetworkKind::Unknown
    };
    Network {
        kind,
        metered: (kind == NetworkKind::Cellular).then_some(true),
    }
}

/// `sysctl -n kern.boottime`: `{ sec = 1700000000, usec = 0 } Tue ...`.
pub(crate) fn parse_boottime(text: &str, now: i64) -> Option<u64> {
    let sec: i64 = text
        .split("sec =")
        .nth(1)?
        .split(',')
        .next()?
        .trim()
        .parse()
        .ok()?;
    u64::try_from(now.checked_sub(sec)?).ok()
}

/// `/proc/uptime`: seconds up, then idle seconds.
pub(crate) fn parse_proc_uptime(text: &str) -> Option<u64> {
    let secs: f64 = text.split_whitespace().next()?.parse().ok()?;
    (secs >= 0.0).then_some(secs as u64)
}

/// `ps -Ao pcpu=,comm=` (one process a line): the busiest by CPU, program name only. A process
/// that ran under a path shows just its last component.
pub(crate) fn parse_ps(text: &str, take: usize) -> Vec<Process> {
    let mut rows: Vec<Process> = text
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            let (cpu, comm) = l.split_once(char::is_whitespace)?;
            let cpu: f32 = cpu.parse().ok()?;
            let name = comm.trim().rsplit('/').next()?.trim();
            (cpu > 0.0 && !name.is_empty()).then(|| Process {
                name: name.chars().take(48).collect(),
                cpu_percent: cpu,
            })
        })
        .collect();
    rows.sort_by(|a, b| b.cpu_percent.total_cmp(&a.cpu_percent));
    // The same program run many times is one line.
    let mut seen = Vec::<String>::new();
    rows.retain(|p| {
        if seen.contains(&p.name) {
            false
        } else {
            seen.push(p.name.clone());
            true
        }
    });
    rows.truncate(take);
    rows
}

// ---- collection ----

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "android") {
        "android"
    } else {
        "linux"
    }
}

fn measure(hq: Option<HqHost>) -> MachineFacts {
    let load = crate::load::read();
    let macos = cfg!(target_os = "macos");
    let sysfs_power = power_from_sysfs(Path::new("/sys/class/power_supply"));
    let uptime_secs = std::fs::read_to_string("/proc/uptime")
        .ok()
        .as_deref()
        .and_then(parse_proc_uptime)
        .or_else(|| {
            run(&["sysctl", "-n", "kern.boottime"])
                .as_deref()
                .and_then(|t| parse_boottime(t, now()))
        });
    let wifi_device = if macos {
        run(&["networksetup", "-listallhardwareports"])
            .as_deref()
            .and_then(parse_wifi_device)
    } else {
        None
    };
    let iface = std::fs::read_to_string("/proc/net/route")
        .ok()
        .as_deref()
        .and_then(parse_proc_route)
        .or_else(|| {
            run(&["route", "-n", "get", "default"])
                .as_deref()
                .and_then(parse_route_get)
        });
    let installed =
        crate::programs::installed(&PROGRAMS.iter().map(|s| s.to_string()).collect::<Vec<_>>())
            .unwrap_or_default();
    MachineFacts {
        schema: SCHEMA,
        platform: platform().into(),
        taken_at: now(),
        uptime_secs,
        disks: run(&["df", "-kP"])
            .as_deref()
            .map(parse_df)
            .unwrap_or_default(),
        power: sysfs_power.or_else(|| {
            run(&["pmset", "-g", "batt"])
                .as_deref()
                .and_then(parse_pmset_batt)
        }),
        thermal: thermal_from_sysfs(Path::new("/sys/class/thermal")).or_else(|| {
            run(&["pmset", "-g", "therm"])
                .as_deref()
                .and_then(parse_pmset_therm)
        }),
        memory: Some(Memory {
            free_percent: load.memory_free_percent,
            pressure: load.pressure.map(str::to_string),
        })
        .filter(|m| m.free_percent.is_some() || m.pressure.is_some()),
        load_1m: load.load_1m,
        cpus: load.cpus as u32,
        network: iface.map(|i| network_of(&i, wifi_device.as_deref())),
        hq,
        installed,
        top_processes: run(&["ps", "-Ao", "pcpu=,comm="])
            .as_deref()
            .map(|t| parse_ps(t, MAX_PROCESSES))
            .unwrap_or_default(),
    }
}

/// The machine's facts now, from a short cache. `hq` is the host's own account (build, agents),
/// filled in by the caller on every ask because it changes faster than the cache.
pub(crate) fn read(hq: Option<HqHost>) -> MachineFacts {
    static CACHE: Mutex<Option<(Instant, MachineFacts)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, facts)) = cache.as_ref()
        && at.elapsed() < CACHE_TTL
    {
        return MachineFacts {
            hq,
            ..facts.clone()
        };
    }
    let facts = measure(hq.clone());
    *cache = Some((
        Instant::now(),
        MachineFacts {
            hq: None,
            ..facts.clone()
        },
    ));
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB_K: u64 = 1024 * 1024;

    #[test]
    fn df_keeps_real_volumes_and_drops_the_macos_system_noise() {
        let text = format!(
            "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
             /dev/disk3s1s1 {t} 15000000 {a} 10% /\n\
             devfs 400 400 0 100% /dev\n\
             /dev/disk3s6 {t} 1 {a} 1% /System/Volumes/VM\n\
             /dev/disk3s5 {t} 400000000 {a} 45% /System/Volumes/Data\n\
             /dev/disk5s1 1000 10 990 1% /Volumes/My Backup\n",
            t = 500 * GIB_K,
            a = 80 * GIB_K
        );
        let disks = parse_df(&text);
        let mounts: Vec<&str> = disks.iter().map(|d| d.mount.as_str()).collect();
        assert_eq!(mounts, ["/", "/System/Volumes/Data", "/Volumes/My Backup"]);
        assert_eq!(disks[0].free_bytes, 80 * GIB_K * 1024);
    }

    #[test]
    fn df_text_that_is_not_a_table_gives_no_disks() {
        assert!(parse_df("").is_empty());
        assert!(parse_df("df: unknown option").is_empty());
        assert!(parse_df("h\n/dev/x notanumber 1 2 3% /").is_empty());
    }

    #[test]
    fn pmset_batt_reads_charge_and_charger() {
        let on = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=4)\t87%; charging; 1:23 remaining present: true\n";
        assert_eq!(
            parse_pmset_batt(on),
            Some(Power {
                battery_percent: Some(87),
                on_charger: Some(true)
            })
        );
        let off = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=4)\t14%; discharging; 0:40 remaining present: true\n";
        let p = parse_pmset_batt(off).unwrap();
        assert_eq!((p.battery_percent, p.on_charger), (Some(14), Some(false)));
        // A desktop has no battery line: only the mains is said.
        let desktop = "Now drawing from 'AC Power'\n";
        let p = parse_pmset_batt(desktop).unwrap();
        assert_eq!((p.battery_percent, p.on_charger), (None, Some(true)));
        assert_eq!(parse_pmset_batt("pmset: not supported"), None);
    }

    #[test]
    fn sysfs_power_reads_a_battery_and_the_mains() {
        let dir = tempfile::tempdir().unwrap();
        let bat = dir.path().join("BAT0");
        let ac = dir.path().join("AC");
        std::fs::create_dir_all(&bat).unwrap();
        std::fs::create_dir_all(&ac).unwrap();
        std::fs::write(bat.join("type"), "Battery\n").unwrap();
        std::fs::write(bat.join("capacity"), "55\n").unwrap();
        std::fs::write(bat.join("status"), "Discharging\n").unwrap();
        std::fs::write(ac.join("type"), "Mains\n").unwrap();
        std::fs::write(ac.join("online"), "0\n").unwrap();
        let p = power_from_sysfs(dir.path()).unwrap();
        assert_eq!((p.battery_percent, p.on_charger), (Some(55), Some(false)));
        std::fs::write(ac.join("online"), "1\n").unwrap();
        assert_eq!(power_from_sysfs(dir.path()).unwrap().on_charger, Some(true));
        // Nothing there (a server): nothing said.
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(power_from_sysfs(empty.path()), None);
    }

    #[test]
    fn thermal_reads_the_throttle_and_the_hottest_sensor() {
        let t = parse_pmset_therm(
            "Note: No thermal warning level has been recorded\nCPU_Speed_Limit \t= 70\n",
        )
        .unwrap();
        assert_eq!(t.throttled, Some(true));
        let t = parse_pmset_therm("CPU_Speed_Limit = 100").unwrap();
        assert_eq!(t.throttled, Some(false));
        assert_eq!(parse_pmset_therm("no such line"), None);

        let dir = tempfile::tempdir().unwrap();
        for (zone, temp) in [
            ("thermal_zone0", "45000"),
            ("thermal_zone1", "71500"),
            ("thermal_zone2", "0"),
        ] {
            let z = dir.path().join(zone);
            std::fs::create_dir_all(&z).unwrap();
            std::fs::write(z.join("temp"), temp).unwrap();
        }
        assert_eq!(thermal_from_sysfs(dir.path()).unwrap().celsius, Some(71.5));
    }

    #[test]
    fn the_default_route_names_the_interface_and_its_kind() {
        let route = "Iface\tDestination\tGateway\tFlags\nwlan0\t00000000\t0101A8C0\t0003\nwlan0\t0001A8C0\t00000000\t0001\n";
        assert_eq!(parse_proc_route(route).as_deref(), Some("wlan0"));
        assert_eq!(
            parse_route_get("   route to: default\n  interface: en0\n").as_deref(),
            Some("en0")
        );
        let ports = "Hardware Port: Ethernet\nDevice: en5\n\nHardware Port: Wi-Fi\nDevice: en0\n";
        assert_eq!(parse_wifi_device(ports).as_deref(), Some("en0"));
        assert_eq!(network_of("en0", Some("en0")).kind, NetworkKind::Wifi);
        assert_eq!(network_of("en5", Some("en0")).kind, NetworkKind::Ethernet);
        let cell = network_of("rmnet_data1", None);
        assert_eq!(
            (cell.kind, cell.metered),
            (NetworkKind::Cellular, Some(true))
        );
        // Wi-Fi might be a phone's hotspot: never said to be metered.
        assert_eq!(network_of("wlan0", None).metered, None);
    }

    #[test]
    fn uptime_comes_from_either_platforms_text() {
        assert_eq!(parse_proc_uptime("3600.55 7000.2\n"), Some(3600));
        assert_eq!(
            parse_boottime("{ sec = 1700000000, usec = 123 } Tue Nov 14", 1_700_003_600),
            Some(3600)
        );
        assert_eq!(parse_boottime("garbage", 5), None);
        // A boot time in the future is not an uptime.
        assert_eq!(parse_boottime("{ sec = 99, usec = 0 }", 5), None);
    }

    #[test]
    fn processes_are_busiest_first_by_program_name_only() {
        let text = " 55.2 /Applications/Xcode.app/Contents/MacOS/Xcode\n 12.0 cargo\n 30.1 cargo\n  0.0 idle\n  8.5 /usr/bin/ssh\n";
        let p = parse_ps(text, 3);
        let names: Vec<&str> = p.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Xcode", "cargo", "ssh"]);
        assert_eq!(p[1].cpu_percent, 30.1);
    }

    #[test]
    fn this_machine_answers_with_its_cores_and_the_host_account_given() {
        let facts = read(Some(HqHost {
            version: "v".into(),
            build_sha: String::new(),
            agents: 2,
            agents_working: 1,
        }));
        assert_eq!(facts.schema, SCHEMA);
        assert!(facts.cpus >= 1);
        assert_eq!(facts.hq.as_ref().map(|h| h.agents), Some(2));
        // The cached second read keeps the caller's own account, not the first caller's.
        let again = read(None);
        assert_eq!(again.hq, None);
    }
}
