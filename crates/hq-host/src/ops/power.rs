//! Sleeping and restarting this machine, and whether HQ could still reach it afterwards.
//!
//! A machine that restarts to a login screen or a disk passphrase is out of HQ's reach until
//! someone sits down at it, so a restart is refused there unless the owner's card said so and they
//! accepted it.

use hq_core::machine_ops::{Gate, OpResult, Outcome, PowerGates};

use super::services::{self, Found};
use super::{Env, Machine, Platform, busy_refusal, result};

const MAC_RESTART: &str = "tell application \"loginwindow\" to «event aevtrrst»";

fn said(machine: &dyn Machine, argv: &[&str]) -> Option<String> {
    machine
        .run(argv)
        .ok()
        .filter(|r| r.ok)
        .map(|r| r.stdout.trim().to_string())
}

fn yes() -> Gate {
    Gate {
        allowed: true,
        why: String::new(),
    }
}

fn no(why: &str) -> Gate {
    Gate {
        allowed: false,
        why: why.into(),
    }
}

/// What logind answers to `CanSuspend` or `CanReboot` for this user, without doing it.
fn logind(machine: &dyn Machine, method: &str) -> Gate {
    let answer = said(
        machine,
        &[
            "busctl",
            "call",
            "org.freedesktop.login1",
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
            method,
        ],
    );
    match answer.as_deref() {
        Some("s \"yes\"") => yes(),
        Some("s \"challenge\"") => no("this computer asks for an administrator password for it"),
        Some(_) => no("this computer does not let HQ's user do it"),
        None => no("HQ cannot tell whether this computer allows it"),
    }
}

/// Why the machine would not be reachable again after a restart, or `None`.
fn stays_off(env: &Env, found: &[Found], machine: &dyn Machine) -> Option<&'static str> {
    if !services::host_is_managed(env, found) {
        return Some(
            "its helper host is not installed as a service, so nothing would start it again",
        );
    }
    match env.platform {
        Platform::Mac => {
            if !said(machine, &["fdesetup", "status"])
                .is_some_and(|s| s.contains("FileVault is Off"))
            {
                return Some(
                    "its disk is encrypted with FileVault, so it waits at the login screen until someone types the password there",
                );
            }
            let auto_login = said(
                machine,
                &[
                    "defaults",
                    "read",
                    "/Library/Preferences/com.apple.loginwindow",
                    "autoLoginUser",
                ],
            );
            (auto_login.as_deref() != Some(env.user.as_str())).then_some(
                "automatic login is off for this user, so HQ's host starts only once someone logs in there",
            )
        }
        Platform::Linux => {
            if said(machine, &["lsblk", "-rno", "TYPE"])
                .is_none_or(|s| s.lines().any(|l| l.trim() == "crypt"))
            {
                return Some(
                    "its disk is encrypted, so it may wait for the passphrase at boot until someone types it there",
                );
            }
            let linger = said(
                machine,
                &["loginctl", "show-user", &env.user, "-p", "Linger"],
            );
            (linger.as_deref() != Some("Linger=yes")).then_some(
                "lingering is off for this user, so HQ's host starts only once someone logs in there",
            )
        }
        Platform::Other => Some("HQ does not know how this computer starts"),
    }
}

pub(super) fn gates(env: &Env, found: &[Found], machine: &dyn Machine) -> PowerGates {
    let (sleep, restart) = match env.platform {
        Platform::Mac => (yes(), yes()),
        Platform::Linux => (logind(machine, "CanSuspend"), logind(machine, "CanReboot")),
        Platform::Other => (
            no("HQ cannot put this computer to sleep"),
            no("HQ cannot restart this computer"),
        ),
    };
    let why = stays_off(env, found, machine);
    PowerGates {
        sleep,
        restart,
        comes_back: why.is_none(),
        comes_back_why_not: why.unwrap_or_default().into(),
    }
}

pub(super) fn sleep(env: &Env, found: &[Found], machine: &dyn Machine) -> OpResult {
    let gate = gates(env, found, machine).sleep;
    if !gate.allowed {
        return result("sleep", Outcome::Skipped, gate.why);
    }
    let argv: &[&str] = match env.platform {
        Platform::Mac => &["pmset", "sleepnow"],
        _ => &["systemctl", "suspend"],
    };
    machine.later(argv.iter().map(ToString::to_string).collect());
    result("sleep", Outcome::Scheduled, "")
}

pub(super) fn restart(
    env: &Env,
    found: &[Found],
    machine: &dyn Machine,
    even_if_busy: bool,
    ok_if_it_stays_off: bool,
) -> OpResult {
    let gates = gates(env, found, machine);
    if !gates.restart.allowed {
        return result("restart", Outcome::Skipped, gates.restart.why);
    }
    if let Some(why) = busy_refusal(env, even_if_busy) {
        return result("restart", Outcome::Skipped, why);
    }
    if !gates.comes_back && !ok_if_it_stays_off {
        return result(
            "restart",
            Outcome::Skipped,
            format!("HQ could not reach it again: {}", gates.comes_back_why_not),
        );
    }
    let argv: &[&str] = match env.platform {
        Platform::Mac => &["osascript", "-e", MAC_RESTART],
        _ => &["systemctl", "reboot"],
    };
    machine.later(argv.iter().map(ToString::to_string).collect());
    result("restart", Outcome::Scheduled, "")
}
