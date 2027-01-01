//! What a machine says about itself: disk per volume, power, heat, memory, network, uptime, HQ's
//! own host, the agent programs installed, and the busiest processes.
//!
//! One shape for every machine HQ knows (a laptop's host answers `host.facts`; a phone fills the
//! same shape from its own read-only device state). The numbers are typed and bounded, produced
//! with no shell line and no card, so reading them is never an approval. A reader that cannot tell
//! leaves a field empty: nothing here is ever a guessed zero. Process names are the program name
//! only, never a command line.
//!
//! The breach rules live here too, so the machine registry, the brief and the placement score all
//! read the same limits.

use serde::{Deserialize, Serialize};

/// The shape's version, so an older reader can tell a newer one.
pub const SCHEMA: u32 = 1;
/// The free space HQ keeps on a computer: below it the owner is told, a clean is offered and
/// other computers are preferred for new work. The owner lowered it from 15 to 10 GB for a tight disk.
pub const DEFAULT_MIN_FREE_GIB: f64 = 10.0;
/// A battery below this percent and not charging is a breach.
pub const LOW_BATTERY_PERCENT: u8 = 20;
/// A temperature at or above this many degrees Celsius is a breach.
pub const HOT_CELSIUS: f32 = 90.0;
/// Programs worth knowing about on a machine HQ may start helpers on. A host looks for these on
/// its own search path, and a reader that shows tool names shows only these, so a machine cannot
/// put a word of its own choosing in front of a model.
pub const KNOWN_PROGRAMS: &[&str] = &[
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
/// Most volumes and processes one report carries.
pub const MAX_DISKS: usize = 8;
pub const MAX_PROCESSES: usize = 5;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Disk {
    /// Where the volume is mounted.
    pub mount: String,
    pub total_bytes: u64,
    /// What an ordinary user can still write.
    pub free_bytes: u64,
}

impl Disk {
    pub fn free_gib(&self) -> f64 {
        self.free_bytes as f64 / (1024.0 * 1024.0 * 1024.0)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Power {
    /// Battery charge, when the machine has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_percent: Option<u8>,
    /// Whether the machine is drawing from a charger or the mains. A desktop is always `true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_charger: Option<bool>,
    /// How the battery is doing, one word: `good`, `overheat`, `dead`, `over_voltage`, `failure`
    /// or `cold`. A phone says it (Android reports it); a computer does not yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<String>,
    /// What is charging it, one word: `ac`, `usb`, `wireless` or `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge_type: Option<String>,
    /// The machine's own battery saver is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saver: Option<bool>,
    /// What the battery holds now against what it held new, percent. A computer says it; a phone
    /// does not (Android gives it only on some versions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity_percent: Option<u8>,
    /// Charge cycles the battery has been through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycles: Option<u32>,
    /// Minutes the charge lasts at the present draw. Only while running on the battery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes_to_empty: Option<u32>,
}

/// The words a battery's health may be told in. Anything else is dropped.
pub const BATTERY_HEALTH_WORDS: &[&str] = &[
    "good",
    "overheat",
    "dead",
    "over_voltage",
    "failure",
    "cold",
];
/// The words a charge source may be told in.
pub const CHARGE_TYPE_WORDS: &[&str] = &["ac", "usb", "wireless", "none"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkKind {
    Wifi,
    Ethernet,
    Cellular,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Network {
    pub kind: NetworkKind,
    /// Whether the connection is paid by the megabyte. Only said for what is certain (cellular);
    /// a Wi-Fi link can be a phone's hotspot and the machine cannot tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metered: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thermal {
    /// The hottest sensor, in degrees Celsius, when the machine shows one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub celsius: Option<f32>,
    /// The machine is slowing itself down to stay cool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub throttled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Memory {
    /// Memory a program could still get, percent of all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_percent: Option<f64>,
    /// macOS memory pressure: `normal`, `warn` or `critical`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Process {
    /// The program name, nothing else.
    pub name: String,
    pub cpu_percent: f32,
}

/// The longest process name kept.
const MAX_PROGRAM_CHARS: usize = 48;
/// A word this long that mixes letters and digits reads as a key, not as part of a name.
const KEY_LIKE_CHARS: usize = 20;

/// The program's own name out of what `ps` calls it: no folder, and nothing that looks like its
/// arguments. A program may rewrite its own title (Node does), and then `ps` answers with the
/// whole command line, keys and all. So the text ends at the first later word that is a flag, an
/// assignment, a header, an address or a long run of letters and digits, and known key shapes are
/// removed from what is left.
pub fn program_name(comm: &str) -> String {
    let looks_like_argument = |w: &str| {
        w.starts_with('-')
            || w.contains('=')
            || w.ends_with(':')
            || w.contains("://")
            // A folder name in a path with spaces is not a key, however long.
            || (!w.contains('/')
                && w.len() >= KEY_LIKE_CHARS
                && w.chars().any(|c| c.is_ascii_digit())
                && w.chars().any(|c| c.is_ascii_alphabetic()))
    };
    let mut words = comm.split_whitespace();
    let mut kept: Vec<&str> = words.next().into_iter().collect();
    kept.extend(words.take_while(|w| !looks_like_argument(w)));
    let text = kept.join(" ");
    let name = text.rsplit('/').next().unwrap_or_default().trim();
    crate::redact::redact_secrets(name)
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_PROGRAM_CHARS)
        .collect()
}

/// HQ's own host on the machine.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HqHost {
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub build_sha: String,
    pub agents: u32,
    pub agents_working: u32,
    /// A service manager starts this host again when it exits, so it can update itself. `None`
    /// from a host that does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<bool>,
    /// HQ can ask this host to update itself, however it was started. `None` from a build that
    /// only did so under a service manager (see `service`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updates_itself: Option<bool>,
}

/// Bytes one app moved, by the kind of link they took.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Traffic {
    pub mobile_bytes: u64,
    pub wifi_bytes: u64,
}

/// HQ's own traffic on a phone, as Android counts it for the app (the hub included), so it is
/// what HQ cost and not what the whole phone used. A week is today and the six days before.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataUse {
    pub today: Traffic,
    pub last_7_days: Traffic,
    pub this_month: Traffic,
    /// How much of the above went on downloading new versions of HQ. `None` from an app that does
    /// not count them apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updates: Option<PeriodUse>,
}

/// One kind of traffic in the three periods of [`DataUse`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeriodUse {
    pub today: Traffic,
    pub last_7_days: Traffic,
    pub this_month: Traffic,
}

impl Power {
    /// Why queued work should wait for this battery: low and not on a charger, or overheating.
    /// `None` when it is fine or the device did not say.
    pub fn hold_reason(&self) -> Option<String> {
        if self.health.as_deref() == Some("overheat") {
            return Some("battery overheating".into());
        }
        match (self.battery_percent, self.on_charger) {
            (Some(pct), Some(false)) if pct < LOW_BATTERY_PERCENT => {
                Some(format!("battery at {pct}% and not on a charger"))
            }
            _ => None,
        }
    }
}

/// Most serial ports, and most Android devices, one report carries.
pub const MAX_ATTACHED: usize = 8;
/// The names a board or adapter's serial port starts with, on Linux and on a Mac.
const SERIAL_PREFIXES: &[&str] = &[
    "/dev/ttyUSB",
    "/dev/ttyACM",
    "/dev/cu.usbserial",
    "/dev/cu.usbmodem",
    "/dev/cu.wchusbserial",
    "/dev/cu.SLAB_USBtoUART",
];
/// The words an attached Android device's state is told in.
pub const ANDROID_STATE_WORDS: &[&str] = &["ready", "unauthorized", "offline", "other"];

/// What is plugged into a computer that work can be done on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Attached {
    /// Serial ports a board or adapter shows up as, each the path to hand a tool.
    #[serde(default)]
    pub serial_ports: Vec<String>,
    /// Phones and tablets the computer's adb server sees. `None` when no adb server is running,
    /// which is not the same as none plugged in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub android: Option<Vec<AndroidDevice>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AndroidDevice {
    /// One of [`ANDROID_STATE_WORDS`].
    pub state: String,
    /// The model code, such as `SM_N975F`, only when it reads as a code (see [`is_model_code`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Reached over the network (adb over Wi-Fi), not by a cable.
    #[serde(default)]
    pub over_network: bool,
}

/// Whether `path` is a serial port path of a known shape. The end of the name can come from the
/// board itself, so it is held to letters, digits, `-` and `_`.
pub fn is_serial_port(path: &str) -> bool {
    SERIAL_PREFIXES.iter().any(|prefix| {
        path.strip_prefix(prefix).is_some_and(|rest| {
            rest.len() <= 24
                && rest
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
    })
}

/// Whether a device's model string reads as a model code. The device chooses it, so anything that
/// could be a sentence is refused: at most 24 letters, digits, `-` and `_`, with at most two
/// separators.
pub fn is_model_code(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= 24
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && model.chars().filter(|c| *c == '-' || *c == '_').count() <= 2
}

/// The longest text one spec keeps.
const MAX_SPEC_CHARS: usize = 64;

/// What a machine is, as opposed to how it is doing. The words are the machine's own, so they are
/// for the owner's screens only: nothing a model reads (`device_state`, `host_overview`) carries
/// them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Specs {
    /// The system and its version, e.g. `macOS 15.5` or `Ubuntu 24.04 LTS`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    /// The hardware's own name, e.g. `MacBook Air`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The processor's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chip: Option<String>,
    /// All the memory the machine has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    /// `aarch64`, `x86_64`, ...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
}

/// One spec as a short plain line: letters, digits and a little punctuation, or nothing. Board
/// makers' blanks ("To be filled by O.E.M.") are nothing too.
pub fn spec_text(raw: &str) -> Option<String> {
    const BLANKS: &[&str] = &[
        "to be filled by o.e.m.",
        "system product name",
        "system version",
        "default string",
        "not applicable",
        "not specified",
        "unknown",
    ];
    let kept: String = raw
        .chars()
        .filter(|c| c.is_alphanumeric() || " .,-_()@/+'".contains(*c))
        .collect();
    let line = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    let line: String = line.chars().take(MAX_SPEC_CHARS).collect();
    let line = line.trim();
    (!line.is_empty() && !BLANKS.contains(&line.to_lowercase().as_str())).then(|| line.to_string())
}

impl Specs {
    /// The specs with every text held to [`spec_text`], or nothing when none is left.
    pub fn sanitized(self) -> Option<Specs> {
        const MAX_MEMORY_BYTES: u64 = 1 << 50;
        let text = |v: Option<String>| v.as_deref().and_then(spec_text);
        let out = Specs {
            os: text(self.os),
            model: text(self.model),
            chip: text(self.chip),
            memory_bytes: self
                .memory_bytes
                .filter(|b| (1..MAX_MEMORY_BYTES).contains(b)),
            arch: text(self.arch),
        };
        (out != Specs::default()).then_some(out)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MachineFacts {
    pub schema: u32,
    /// `macos`, `linux` or `android`.
    pub platform: String,
    /// Unix seconds when the machine took these readings.
    pub taken_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uptime_secs: Option<u64>,
    #[serde(default)]
    pub disks: Vec<Disk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power: Option<Power>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal: Option<Thermal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<Memory>,
    /// Swap in use, percent of the swap the machine has. Shown with the memory readings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swap_used_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_1m: Option<f64>,
    #[serde(default)]
    pub cpus: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<Network>,
    /// HQ's own data use, from a phone's app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_use: Option<DataUse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hq: Option<HqHost>,
    /// Agent programs and tools found on the machine's search path.
    #[serde(default)]
    pub installed: Vec<String>,
    #[serde(default)]
    pub top_processes: Vec<Process>,
    /// Whether this computer has a sandbox program, so a helper can start here the normal way.
    /// `None` from a build that does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<bool>,
    /// Boards and phones plugged in. `None` when the machine's build does not look.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attached: Option<Attached>,
    /// What the machine is. `None` from a build that does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specs: Option<Specs>,
    /// When each group (`power`, `thermal`, `memory`, `network`, `data_use`, `disks`) was measured, unix
    /// seconds, where that differs from `taken_at`. A phone's app and its hub measure on different
    /// clocks, so one report can mix readings of different ages. Empty means all at `taken_at`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub parts_at: std::collections::BTreeMap<String, i64>,
    /// Who took the readings: `self` (the device's own app and hub), `host` (a terminal host asked
    /// through the gate) or `bridge` (a paired device asked over the bridge). Said by the reader,
    /// never trusted from the report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_by: Option<String>,
}
/// The words `measured_by` may hold.
pub const MEASURED_BY_WORDS: &[&str] = &["self", "host", "bridge"];

/// What the machine is held to. One list for every machine today; a per-machine spec is later work.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Targets {
    pub min_free_gib: f64,
}

impl Default for Targets {
    fn default() -> Self {
        Self {
            min_free_gib: DEFAULT_MIN_FREE_GIB,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BreachKind {
    DiskLow,
    BatteryLow,
    Hot,
    MemoryCritical,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Breach {
    pub kind: BreachKind,
    /// One plain sentence for the owner.
    pub text: String,
}

impl MachineFacts {
    /// The most free space on any volume that can hold work (the volume with the most room: on a
    /// Mac the system volume and the data volume share one pool, so the largest figure is the
    /// honest one).
    pub fn best_free_gib(&self) -> Option<f64> {
        self.disks.iter().map(Disk::free_gib).reduce(f64::max)
    }

    /// Where the machine is outside its targets, in the order worth reading.
    pub fn breaches(&self, targets: &Targets) -> Vec<Breach> {
        let mut out = Vec::new();
        if let Some(free) = self.best_free_gib()
            && free < targets.min_free_gib
        {
            out.push(Breach {
                kind: BreachKind::DiskLow,
                text: format!(
                    "Only {free:.1} GB of disk left, below the {:.0} GB this machine keeps free.",
                    targets.min_free_gib
                ),
            });
        }
        if let Some(p) = &self.power
            && let (Some(pct), Some(false)) = (p.battery_percent, p.on_charger)
            && pct < LOW_BATTERY_PERCENT
        {
            out.push(Breach {
                kind: BreachKind::BatteryLow,
                text: format!("Battery at {pct}% and not on a charger."),
            });
        }
        if let Some(t) = &self.thermal
            && (t.throttled == Some(true) || t.celsius.is_some_and(|c| c >= HOT_CELSIUS))
        {
            out.push(Breach {
                kind: BreachKind::Hot,
                text: match t.celsius {
                    Some(c) => format!("Running hot ({c:.0} C), the machine is slowing down."),
                    None => "Running hot, the machine is slowing itself down.".into(),
                },
            });
        }
        if self
            .memory
            .as_ref()
            .and_then(|m| m.pressure.as_deref())
            .is_some_and(|p| p == "critical")
        {
            out.push(Breach {
                kind: BreachKind::MemoryCritical,
                text: "Memory pressure is critical.".into(),
            });
        }
        out
    }
}

/// Whether the move from `before` to `now` is worth looking at again soon: a breach appeared or
/// went away. Used to read a machine faster than the ten minute rhythm while something is wrong.
pub fn breach_set_changed(before: &[Breach], now: &[Breach]) -> bool {
    let kinds = |b: &[Breach]| {
        let mut k: Vec<_> = b.iter().map(|x| x.kind as u8).collect();
        k.sort_unstable();
        k
    };
    kinds(before) != kinds(now)
}

#[cfg(test)]
mod program_name_tests {
    use super::program_name;

    #[test]
    fn a_rewritten_process_title_never_carries_its_arguments() {
        for (title, name) in [
            // What a Node program does with `process.title`: the key must not survive.
            (
                "mcp --header X-Goog-Api-Key: AQ.not-a-real-key-000000000000",
                "mcp",
            ),
            ("mcp X-Goog-Api-Key: AQ.not-a-real-key-000000000000", "mcp"),
            ("server API_KEY=abc123", "server"),
            ("fetch https://user:pw@example.com/x", "fetch"),
            ("run 0123456789abcdef0123456789", "run"),
        ] {
            assert_eq!(program_name(title), name, "{title}");
        }
    }

    #[test]
    fn ordinary_names_and_paths_keep_their_name() {
        for (comm, name) in [
            ("/usr/sbin/notifyd", "notifyd"),
            ("WindowServer", "WindowServer"),
            (
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome Helper (Renderer)",
                "Google Chrome Helper (Renderer)",
            ),
            (
                "/Library/Application Support/tool-1.2.3-arm64/bin/tool",
                "tool",
            ),
            (
                "npm exec chrome-devtools-mcp@latest",
                "npm exec chrome-devtools-mcp@latest",
            ),
        ] {
            assert_eq!(program_name(comm), name, "{comm}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    fn facts() -> MachineFacts {
        MachineFacts {
            schema: SCHEMA,
            platform: "macos".into(),
            taken_at: 100,
            uptime_secs: Some(3600),
            disks: vec![Disk {
                mount: "/".into(),
                total_bytes: 500 * GIB,
                free_bytes: 80 * GIB,
            }],
            power: Some(Power {
                battery_percent: Some(80),
                on_charger: Some(true),
                ..Default::default()
            }),
            thermal: None,
            memory: Some(Memory {
                free_percent: Some(40.0),
                pressure: Some("normal".into()),
            }),
            load_1m: Some(1.0),
            cpus: 8,
            network: None,
            hq: None,
            installed: vec![],
            top_processes: vec![],
            ..Default::default()
        }
    }

    #[test]
    fn a_healthy_machine_has_no_breach() {
        assert!(facts().breaches(&Targets::default()).is_empty());
    }

    #[test]
    fn disk_below_the_target_is_a_breach_and_says_how_much_is_left() {
        let mut f = facts();
        f.disks[0].free_bytes = 9 * GIB;
        let b = f.breaches(&Targets::default());
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].kind, BreachKind::DiskLow);
        assert!(b[0].text.contains("9.0 GB") && b[0].text.contains("10 GB"));
    }

    #[test]
    fn the_roomiest_volume_decides_so_a_shared_apfs_pool_is_not_counted_twice() {
        let mut f = facts();
        f.disks = vec![
            Disk {
                mount: "/".into(),
                total_bytes: 500 * GIB,
                free_bytes: 20 * GIB,
            },
            Disk {
                mount: "/System/Volumes/Data".into(),
                total_bytes: 500 * GIB,
                free_bytes: 30 * GIB,
            },
        ];
        assert!(f.breaches(&Targets::default()).is_empty());
        assert_eq!(f.best_free_gib().map(|g| g.round() as u64), Some(30));
    }

    #[test]
    fn a_low_battery_only_counts_when_it_is_not_charging() {
        let mut f = facts();
        f.power = Some(Power {
            battery_percent: Some(12),
            on_charger: Some(true),
            ..Default::default()
        });
        assert!(f.breaches(&Targets::default()).is_empty());
        f.power = Some(Power {
            battery_percent: Some(12),
            on_charger: Some(false),
            ..Default::default()
        });
        assert_eq!(
            f.breaches(&Targets::default())[0].kind,
            BreachKind::BatteryLow
        );
        // A machine that does not say whether it is charging is not accused.
        f.power = Some(Power {
            battery_percent: Some(12),
            on_charger: None,
            ..Default::default()
        });
        assert!(f.breaches(&Targets::default()).is_empty());
    }

    #[test]
    fn heat_and_critical_memory_are_breaches() {
        let mut f = facts();
        f.thermal = Some(Thermal {
            celsius: Some(95.0),
            throttled: None,
        });
        f.memory = Some(Memory {
            free_percent: Some(2.0),
            pressure: Some("critical".into()),
        });
        let kinds: Vec<_> = f
            .breaches(&Targets::default())
            .iter()
            .map(|b| b.kind)
            .collect();
        assert_eq!(kinds, [BreachKind::Hot, BreachKind::MemoryCritical]);
    }

    #[test]
    fn a_machine_with_no_readings_has_no_breach_never_a_guessed_one() {
        let f = MachineFacts {
            disks: vec![],
            power: None,
            memory: None,
            ..facts()
        };
        assert!(f.breaches(&Targets::default()).is_empty());
        assert_eq!(f.best_free_gib(), None);
    }

    #[test]
    fn the_breach_set_changes_when_one_appears_or_goes_and_not_when_only_the_words_move() {
        let a = Breach {
            kind: BreachKind::DiskLow,
            text: "9 GB".into(),
        };
        let a2 = Breach {
            kind: BreachKind::DiskLow,
            text: "8 GB".into(),
        };
        assert!(breach_set_changed(&[], std::slice::from_ref(&a)));
        assert!(breach_set_changed(std::slice::from_ref(&a), &[]));
        assert!(!breach_set_changed(&[a], &[a2]));
    }

    #[test]
    fn the_shape_round_trips_and_an_unknown_future_field_is_ignored() {
        let f = facts();
        let mut v = serde_json::to_value(&f).unwrap();
        v["something_new"] = serde_json::json!(1);
        let back: MachineFacts = serde_json::from_value(v).unwrap();
        assert_eq!(back, f);
    }
}
