//! `hq doctor` on a Mac: whether the host may see and click the screen, and, when it may not,
//! whether macOS is holding the permission for an `hq` signed differently. System Settings shows
//! such an entry as on, so the only sign of it is the privacy system's own log.

use hq_host::Client;
use hq_screen::{permission_fix, permission_names};
use serde_json::{Value, json};
use std::process::Stdio;
use std::time::Duration;

/// How far back the privacy log is read. The host asks macOS on every status, so a refusal that
/// still holds is in it.
const LOG_WINDOW: &str = "1h";
/// The log store can be slow to search, and doctor must finish.
const LOG_LIMIT: Duration = Duration::from_secs(30);
/// What macOS logs when a stored permission names a signature the program does not have.
const MISMATCH: &str = "Failed to match existing code requirement";

pub async fn doctor() {
    if !cfg!(target_os = "macos") {
        return;
    }
    // Asked of the host: a permission is the host's, not the terminal's doctor runs in.
    let status = tokio::task::spawn_blocking(|| {
        Client::connect(&hq_core::config::native_host_dir())
            .ok()?
            .call("screen.status", json!({}))
            .ok()
    })
    .await
    .ok()
    .flatten();
    let Some(status) = status else { return };
    let missing = missing_of(&status);
    let log = match permission_names(&missing) {
        Some(_) => privacy_log().await,
        None => None,
    };
    println!("\nScreen control");
    for (label, text) in lines(&status, log.as_deref()) {
        println!("  {label}  {text}");
    }
}

fn missing_of(status: &Value) -> Vec<&str> {
    status["missing"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// The lines to print, from the host's status and, when something is missing, the privacy log.
fn lines(status: &Value, log: Option<&str>) -> Vec<(&'static str, String)> {
    let missing = missing_of(status);
    let Some(names) = permission_names(&missing) else {
        return vec![("ok", "the host may see and control this screen".into())];
    };
    let fix = status["fix"]
        .as_str()
        .map(str::to_string)
        .or_else(|| permission_fix(&missing, None))
        .unwrap_or_default();
    let mut lines = vec![("warn", format!("the host is not allowed {names}. {fix}"))];
    let held: Vec<&str> = log
        .map(mismatched)
        .unwrap_or_default()
        .into_iter()
        .filter(|name| names.contains(name))
        .collect();
    if !held.is_empty() {
        lines.push((
            "warn",
            format!(
                "certificate mismatch: macOS holds {} for an hq signed differently, so it shows \
                 as on and is still refused. Remove the entry with −; turning it off and on may \
                 not be enough.",
                held.join(" and ")
            ),
        ));
    }
    lines
}

/// The permissions the log says are held for another signature of `hq`.
fn mismatched(log: &str) -> Vec<&'static str> {
    // A long message wraps over lines.
    let log = log.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut held = Vec::new();
    for part in log.split(MISMATCH).skip(1) {
        let Some((subject, rest)) = part
            .strip_prefix(" for subject ")
            .and_then(|p| p.split_once(" and service "))
        else {
            continue;
        };
        let ours = subject == "com.agent-hq.hq" || subject.rsplit('/').next() == Some("hq");
        let service = rest.split([' ', ',', ';', ':']).next().unwrap_or_default();
        let name = match service {
            "kTCCServiceScreenCapture" => "Screen Recording",
            "kTCCServiceAccessibility" | "kTCCServicePostEvent" => "Accessibility",
            _ => continue,
        };
        if ours && !held.contains(&name) {
            held.push(name);
        }
    }
    held
}

/// The privacy system's recent refusals over a signature. `None` when this user may not read the
/// log or it takes too long.
async fn privacy_log() -> Option<String> {
    let predicate =
        format!("subsystem == \"com.apple.TCC\" AND eventMessage CONTAINS \"{MISMATCH}\"");
    let mut log = tokio::process::Command::new("/usr/bin/log");
    log.args([
        "show",
        "--style",
        "compact",
        "--last",
        LOG_WINDOW,
        "--predicate",
    ])
    .arg(predicate)
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .kill_on_drop(true);
    let out = tokio::time::timeout(LOG_LIMIT, log.output())
        .await
        .ok()?
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "Filtering the log data using \"subsystem == \"com.apple.TCC\"\"\n\
        10:00:00 E tccd[1] [com.apple.TCC:access] Failed to match existing code requirement for \
        subject /opt/example/bin/hq and service kTCCServiceAccessibility\n\
        10:00:01 E tccd[1] [com.apple.TCC:access] Failed to match existing code requirement for \
        subject com.example.other and service kTCCServiceScreenCapture\n";

    #[test]
    fn only_a_refusal_of_hq_counts() {
        assert_eq!(mismatched(LOG), ["Accessibility"]);
        assert!(mismatched("nothing to see").is_empty());
        let wrapped = "Failed to match existing code requirement for subject\n\
            com.agent-hq.hq and service kTCCServiceScreenCapture";
        assert_eq!(mismatched(wrapped), ["Screen Recording"]);
    }

    #[test]
    fn a_missing_permission_says_what_to_do_and_names_a_mismatch() {
        let status = json!({"missing": ["accessibility"]});
        let out = lines(&status, Some(LOG));
        assert_eq!(out.len(), 2);
        assert!(
            out[0].1.contains("not allowed Accessibility"),
            "{}",
            out[0].1
        );
        assert!(out[1].1.contains("certificate mismatch"), "{}", out[1].1);
        assert_eq!(lines(&status, None).len(), 1);
        assert_eq!(lines(&json!({"missing": []}), None)[0].0, "ok");
    }
}
