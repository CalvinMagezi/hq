//! `host.ops`: the fixed things HQ can do to fix a computer it looks after, and what it shows
//! before doing one.
//!
//! One shape for the host that does the work (`hq-host`'s `ops`) and the hub that shows it
//! (`host_fix`). A look reads and changes nothing. An [`Op`] names a thing from a look by id:
//! one of HQ's own services, a process HQ started, or the computer's power. Nothing a caller
//! sends becomes a command line, a service name or a signal target on its own: the host works the
//! list out again and acts only on an id that is still on it.

use serde::{Deserialize, Serialize};

/// The shape's version, so an older reader can tell a newer one.
pub const SCHEMA: u32 = 1;
/// Most processes one look carries.
pub const MAX_PROCESSES: usize = 30;
/// Most processes one call stops.
pub const MAX_STOP: usize = 10;
/// What [`Proc::from`] says for a command the host is running now, rather than a helper's program.
pub const FROM_A_COMMAND: &str = "a command you approved";
/// Longest program name kept in a process id.
pub const MAX_NAME_CHARS: usize = 40;
/// The services of HQ's own a host may restart, by id.
pub const SERVICE_IDS: &[&str] = &["host", "bridge", "daemon", "relay"];

/// What a service is, in the owner's words.
pub fn service_words(id: &str) -> &'static str {
    match id {
        "host" => "the helper host (where coding helpers run)",
        "bridge" => "the link other devices use to reach this computer",
        "daemon" => "HQ itself (chat, schedules and relays)",
        "relay" => "the Telegram and Discord relay",
        _ => "an HQ service",
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Service {
    /// One of [`SERVICE_IDS`].
    pub id: String,
    pub running: bool,
    pub can_restart: bool,
    /// Why it cannot be restarted from here, in plain words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why_not: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Proc {
    /// `<name>:<pid>:<start>`, so a reused process number is never mistaken for the one looked at.
    pub id: String,
    /// The program name only, never a command line.
    pub name: String,
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    pub age_secs: u64,
    /// Its helper is gone and it kept running.
    pub left_over: bool,
    /// The helper it belongs to, or the checkout it runs in; empty when neither is known.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub from: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Gate {
    pub allowed: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PowerGates {
    pub sleep: Gate,
    pub restart: Gate,
    /// After a restart the computer logs in and starts HQ's host by itself, so HQ can reach it.
    pub comes_back: bool,
    /// Why it would not come back, in plain words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comes_back_why_not: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpsLook {
    pub schema: u32,
    pub taken_at: i64,
    pub services: Vec<Service>,
    pub processes: Vec<Proc>,
    /// Processes past [`MAX_PROCESSES`], the quietest ones.
    #[serde(default)]
    pub processes_left_out: u32,
    pub power: PowerGates,
    /// Helpers working or waiting for an answer now: what a restart would cut off.
    #[serde(default)]
    pub helpers_busy: u32,
}

/// One change to a computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    RestartService {
        service: String,
        /// Restart the helper host or restart the computer even with helpers busy.
        #[serde(default)]
        even_if_busy: bool,
    },
    StopProcesses {
        ids: Vec<String>,
    },
    /// Braces so a field nobody listed is refused here too: serde skips that check for a bare variant.
    Sleep {},
    RestartComputer {
        #[serde(default)]
        even_if_busy: bool,
        /// Restart although the computer would not come back within HQ's reach by itself.
        #[serde(default)]
        ok_if_it_stays_off: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Done,
    /// Starts a moment after this reply, because it can cut the connection the reply uses.
    Scheduled,
    /// Left alone on purpose.
    Skipped,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpResult {
    /// The service id, process id, `sleep` or `restart`.
    pub id: String,
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpsReport {
    pub schema: u32,
    pub results: Vec<OpResult>,
}

/// The parts of a process id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcId<'a> {
    pub name: &'a str,
    pub pid: u32,
    pub start: u64,
}

fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+')
}

/// A program name cut down to what an id may hold.
pub fn id_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if name_char(c) { c } else { '_' })
        .take(MAX_NAME_CHARS)
        .collect();
    if cleaned.is_empty() {
        "program".into()
    } else {
        cleaned
    }
}

pub fn proc_id(name: &str, pid: u32, start: u64) -> String {
    format!("{}:{pid}:{start}", id_name(name))
}

pub fn parse_proc_id(id: &str) -> Option<ProcId<'_>> {
    let mut parts = id.split(':');
    let (name, pid, start) = (parts.next()?, parts.next()?, parts.next()?);
    let pid: u32 = pid.parse().ok()?;
    let start: u64 = start.parse().ok()?;
    (parts.next().is_none()
        && !name.is_empty()
        && name.len() <= MAX_NAME_CHARS
        && name.chars().all(name_char)
        && pid > 1)
        .then_some(ProcId { name, pid, start })
}

/// A process id as a card says it.
pub fn describe_proc(id: &str) -> String {
    match parse_proc_id(id) {
        Some(p) => format!("{} (process {})", p.name, p.pid),
        None => "an unknown process".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_id_keeps_the_name_the_number_and_the_start() {
        let id = proc_id("Google Chrome:Helper", 4321, 99);
        assert_eq!(id, "Google_Chrome_Helper:4321:99");
        let p = parse_proc_id(&id).unwrap();
        assert_eq!((p.pid, p.start), (4321, 99));
        assert_eq!(describe_proc(&id), "Google_Chrome_Helper (process 4321)");
    }

    #[test]
    fn a_made_up_id_is_refused() {
        for bad in [
            "",
            "node",
            "node:1:5",
            "node:0:5",
            "node:-4:5",
            "node:4:5:6",
            "a b:4:5",
            ":4:5",
            "../x:4:5",
        ] {
            assert!(parse_proc_id(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn an_op_reads_only_its_own_fields() {
        let op: Op =
            serde_json::from_str(r#"{"op":"restart_service","service":"bridge"}"#).unwrap();
        assert_eq!(
            op,
            Op::RestartService {
                service: "bridge".into(),
                even_if_busy: false
            }
        );
        assert!(serde_json::from_str::<Op>(r#"{"op":"run","argv":["sh"]}"#).is_err());
        assert!(serde_json::from_str::<Op>(r#"{"op":"sleep","argv":["sh"]}"#).is_err());
    }
}
