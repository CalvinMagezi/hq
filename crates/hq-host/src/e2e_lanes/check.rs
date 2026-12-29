//! Running a check file (`ekyuma check`) from inside an approved run.
//!
//! The file is the tester's, so nothing in it decides what the check may reach: the browser gets the
//! run's own addresses, and page scripts only if the run has them. It runs in a process of its own
//! with an empty environment, so it has no login, and a file that asks for one is refused: a file of
//! guesses can tell from what is blanked whether one was the password.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::{is_private_host, origin_of};

/// The largest check file taken, and the largest report read back.
const MAX_FILE: usize = 64 * 1024;
const MAX_REPORT: u64 = 1 << 20;
/// How long one check may run: less than the wait for a lane's reply.
const WITHIN: Duration = Duration::from_secs(45);
/// The most of the report that is passed on.
const MAX_PASSED: usize = 40_000;
const PAGE_LINES: usize = 150;
/// The words a check file takes besides its steps and addresses.
const KEPT: [&str; 6] = [
    "name",
    "network",
    "time_zone",
    "timeout_ms",
    "people",
    "steps",
];

/// What the run allows a check.
pub(super) struct Reach {
    /// The addresses on the run's card, its own app first.
    pub addresses: Vec<String>,
    pub scripts: bool,
}

/// The file as it is run: the tester's steps, on this run's addresses and nothing else.
pub(super) fn prepared(file: &str, reach: &Reach) -> Result<String, String> {
    if file.len() > MAX_FILE {
        return Err(format!("a check file is at most {} KB", MAX_FILE / 1024));
    }
    let given: Map<String, Value> =
        serde_json::from_str(file).map_err(|_| "the check is not a JSON object".to_string())?;
    let mut out = Map::new();
    for (key, value) in &given {
        if KEPT.contains(&key.as_str()) {
            out.insert(key.clone(), value.clone());
        } else if !matches!(
            key.as_str(),
            "base" | "allow" | "allow_private" | "scripts" | "max_requests"
        ) {
            return Err(format!("a check file has no `{key}`"));
        }
    }
    let steps = given.get("steps").and_then(Value::as_array);
    let steps = steps.ok_or("a check needs `steps`")?;
    let signs_in = |s: &Value| {
        ["sign_in", "fill_secret", "login", "secret"]
            .iter()
            .any(|k| s.get(k).is_some())
    };
    if steps.iter().any(signs_in) {
        return Err("checks run here have no logins: leave sign_in and fill_secret out, or repeat a signed-in walk with journey and replay".into());
    }
    let base = given.get("base").and_then(Value::as_str);
    let base = base
        .filter(|b| origin_of(b).is_some_and(|o| reach.addresses.contains(&o)))
        .ok_or_else(|| {
            format!(
                "`base` is one of this run's addresses: {}",
                reach.addresses.join(", ")
            )
        })?;
    out.insert("base".into(), json!(base));
    let (private, own): (Vec<_>, Vec<_>) = reach
        .addresses
        .iter()
        .cloned()
        .partition(|o| is_private_host(o));
    out.insert("allow".into(), json!(own));
    out.insert("allow_private".into(), json!(private));
    out.insert("scripts".into(), json!(reach.scripts));
    Ok(Value::Object(out).to_string())
}

/// Cuts a report down to what a reply should carry.
fn trimmed(mut report: Value) -> Value {
    if let Some(page) = report["failure"]["page"].as_array_mut() {
        page.truncate(PAGE_LINES);
    }
    if report.to_string().len() <= MAX_PASSED {
        return report;
    }
    if let Some(failure) = report["failure"].as_object_mut() {
        failure.remove("page");
    }
    for step in report["steps"].as_array_mut().into_iter().flatten() {
        if let Some(step) = step.as_object_mut() {
            step.remove("problems");
        }
    }
    report["cut"] = json!(true);
    report
}

fn failed(code: &str, message: impl Into<String>) -> Value {
    json!({ "ok": false, "error": { "code": code, "message": message.into() } })
}

/// Runs `text` with the worker's own program, in `dir`. `going` says whether the run it belongs to
/// still is: a run that was stopped takes its check with it.
pub(super) fn run(
    command: &[String],
    dir: &Path,
    name: &str,
    text: &str,
    going: impl Fn() -> bool,
) -> Value {
    let Some((program, args)) = command.split_first() else {
        return failed("unsupported", "no worker command");
    };
    let file = dir.join(format!("{name}.json"));
    if std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&file, text))
        .is_err()
    {
        return failed("check_failed", "the check file could not be written");
    }
    let child = Command::new(program)
        .args(arguments(args, &file))
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let reply = match child {
        Ok(child) => finished(child, going),
        Err(e) => failed("check_failed", format!("the check did not start: {e}")),
    };
    let _ = std::fs::remove_file(&file);
    reply
}

/// The words after the program. The limits a lane is started with are left out: `check` is only
/// read as such when it comes first.
fn arguments(lane: &[String], file: &Path) -> Vec<std::ffi::OsString> {
    let mut words: Vec<std::ffi::OsString> = lane
        .iter()
        .take_while(|a| !a.starts_with("--"))
        .map(Into::into)
        .collect();
    words.extend(["check", "--json", "--max-cpu-secs", "40"].map(Into::into));
    // Only Linux and Android can hold a process to it; the engine refuses it anywhere else.
    if cfg!(any(target_os = "linux", target_os = "android")) {
        words.extend(["--max-memory-mb", "1024"].map(Into::into));
    }
    words.push(file.into());
    words
}

fn drain(from: impl Read + Send + 'static) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut from = from;
        let mut text = Vec::new();
        let _ = (&mut from).take(MAX_REPORT).read_to_end(&mut text);
        let _ = std::io::copy(&mut from, &mut std::io::sink());
        String::from_utf8_lossy(&text).into_owned()
    })
}

fn finished(mut child: std::process::Child, going: impl Fn() -> bool) -> Value {
    let out = child.stdout.take().map(drain);
    let err = child.stderr.take().map(drain);
    let began = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if began.elapsed() < WITHIN && going() => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let text = |h: Option<std::thread::JoinHandle<String>>| {
        h.and_then(|h| h.join().ok()).unwrap_or_default()
    };
    let (out, err) = (text(out), text(err));
    let Some(status) = status else {
        return failed(
            "check_timeout",
            format!(
                "the check did not finish within {} s: split it into shorter ones",
                WITHIN.as_secs()
            ),
        );
    };
    let report = serde_json::from_str::<Value>(out.trim())
        .ok()
        .and_then(|mut v| v["checks"].get_mut(0).map(Value::take));
    match report {
        Some(mut report) => {
            if let Some(r) = report.as_object_mut() {
                r.remove("file");
            }
            json!({ "ok": true, "result": trimmed(report) })
        }
        // The engine writes these words itself, never from a page.
        None => {
            let why = err.lines().last().unwrap_or_default();
            let why = why.rsplit_once(".json: ").map_or(why, |(_, w)| w);
            let why: String = why.chars().take(300).collect();
            failed(
                "check_failed",
                format!("the check could not be run ({status}): {why}"),
            )
        }
    }
}

#[cfg(test)]
mod tests;
