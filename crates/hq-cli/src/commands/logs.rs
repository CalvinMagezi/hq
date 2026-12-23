use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Result, bail};
use hq_core::config::HqConfig;

/// Every part of HQ with a log of its own.
const PARTS: [&str; 4] = ["daemon", "host", "bridge", "web"];
/// How much of a log's end is searched for its error lines.
const ERROR_SEARCH_BYTES: u64 = 4 * 1024 * 1024;

/// Show or follow recent log lines: from journald when systemd runs HQ here, from the log files
/// otherwise.
pub fn run(target: &str, lines: usize, follow: bool, errors: bool) -> Result<()> {
    let parts = parts(target)?;
    let units = units(&parts);
    if let Some(user) = units.first().map(|(user, _)| *user) {
        let units: Vec<&str> = units
            .iter()
            .filter(|(u, _)| *u == user)
            .map(|(_, unit)| *unit)
            .collect();
        return finish(journal(user, &units, lines, follow, errors).status()?);
    }
    let files: Vec<PathBuf> = parts.iter().filter_map(|part| log_file(part)).collect();
    if files.is_empty() {
        println!("There is no log for {target} on this machine yet.");
        return Ok(());
    }
    match (errors, follow) {
        (false, _) => finish(tail(&files, lines, follow).status()?),
        (true, false) => {
            for file in &files {
                if files.len() > 1 {
                    println!("==> {} <==", file.display());
                }
                for line in last_errors(file, lines)? {
                    println!("{line}");
                }
            }
            Ok(())
        }
        (true, true) => {
            let mut child = tail(&files, 0, true).stdout(Stdio::piped()).spawn()?;
            if let Some(out) = child.stdout.take() {
                for line in BufReader::new(out).lines() {
                    let line = line?;
                    if is_error(&line) {
                        println!("{line}");
                    }
                }
            }
            finish(child.wait()?)
        }
    }
}

/// The parts of HQ `target` names. The daemon and the chat relays are one process with one log.
fn parts(target: &str) -> Result<Vec<&'static str>> {
    Ok(match target {
        "all" => PARTS.to_vec(),
        "daemon" | "agent" | "relay" | "discord" | "telegram" | "tg" => vec!["daemon"],
        "host" => vec!["host"],
        "bridge" => vec!["bridge"],
        "web" | "pwa" => vec!["web"],
        other => bail!(
            "there is no log called {other}; use one of: all, {}",
            PARTS.join(", ")
        ),
    })
}

fn finish(status: std::process::ExitStatus) -> Result<()> {
    if !status.success() {
        bail!("log reader exited with {status}");
    }
    Ok(())
}

/// The systemd units on this machine that run `parts`, and whether each is the user's own.
fn units(parts: &[&str]) -> Vec<(bool, &'static str)> {
    if !cfg!(target_os = "linux") {
        return Vec::new();
    }
    let known = [
        ("daemon", false, "hq.service"),
        ("daemon", true, "agent-hq-daemon.service"),
        ("daemon", true, "agent-hq-relay.service"),
        ("host", true, "hq-host.service"),
        ("bridge", true, "hq-bridge.service"),
    ];
    known
        .into_iter()
        .filter(|(part, _, _)| parts.contains(part))
        .filter(|(_, user, unit)| {
            let mut cmd = Command::new("systemctl");
            if *user {
                cmd.arg("--user");
            }
            cmd.args(["cat", unit])
                .output()
                .is_ok_and(|o| o.status.success())
        })
        .map(|(_, user, unit)| (user, unit))
        .collect()
}

fn journal(user: bool, units: &[&str], lines: usize, follow: bool, errors: bool) -> Command {
    let mut cmd = Command::new("journalctl");
    if user {
        cmd.arg("--user");
    }
    for unit in units {
        cmd.args(["-u", unit]);
    }
    cmd.args(["--no-pager", "-n"]).arg(lines.to_string());
    if follow {
        cmd.arg("-f");
    }
    // Everything the unit writes lands at one priority, so filter on the tracing level.
    if errors {
        cmd.args(["--grep", "ERROR"]);
    }
    cmd
}

fn tail(files: &[PathBuf], lines: usize, follow: bool) -> Command {
    let mut cmd = Command::new("tail");
    cmd.arg("-n").arg(lines.to_string());
    if follow {
        cmd.arg("-f");
    }
    cmd.args(files);
    cmd
}

fn is_error(line: &str) -> bool {
    line.contains("ERROR") || line.contains("panicked at")
}

/// The last `count` error lines near the end of `file`.
fn last_errors(file: &Path, count: usize) -> Result<Vec<String>> {
    let mut log = std::fs::File::open(file)?;
    let len = log.metadata()?.len();
    log.seek(SeekFrom::Start(len.saturating_sub(ERROR_SEARCH_BYTES)))?;
    let mut bytes = Vec::new();
    log.read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let found: Vec<&str> = text.lines().filter(|l| is_error(l)).collect();
    let from = found.len().saturating_sub(count);
    Ok(found[from..].iter().map(|l| l.to_string()).collect())
}

/// Where the service manager writes the daemon's log when it is not journald. The daemon and the
/// relays run as one job, and `hq restart` writes there too.
pub(crate) fn daemon_log() -> PathBuf {
    service_logs().join("hq-agent.log")
}

fn service_logs() -> PathBuf {
    let home = dirs::home_dir().unwrap_or_default();
    if cfg!(target_os = "macos") {
        home.join("Library/Logs")
    } else {
        home.join(".local/share/agent-hq/logs")
    }
}

/// The log of `part`: of the places it can be, the one written last. The desktop app runs the host
/// and the bridge with logs of its own, `hq host install` and `hq bridge install` with launchd's.
fn log_file(part: &str) -> Option<PathBuf> {
    let own = HqConfig::hq_dir().join("logs").join(format!("{part}.log"));
    let service = match part {
        "daemon" => daemon_log(),
        other => service_logs().join(format!("hq-{other}.log")),
    };
    newest([own, service])
}

fn newest(places: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    places
        .into_iter()
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .max_by_key(|(at, _)| *at)
        .map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_is_asked_for_by_any_name_of_its_part() {
        assert_eq!(parts("relay").unwrap(), ["daemon"]);
        assert_eq!(parts("all").unwrap(), PARTS);
        let err = parts("deamon").unwrap_err().to_string();
        assert!(err.contains("daemon, host, bridge, web"), "{err}");
    }

    #[test]
    fn errors_are_the_last_ones_of_the_log() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("x.log");
        let text = "INFO a\nERROR one\nERROR two\nINFO b\nthread 'x' panicked at y\nINFO c\n";
        std::fs::write(&log, text).unwrap();
        assert_eq!(
            last_errors(&log, 2).unwrap(),
            ["ERROR two", "thread 'x' panicked at y"]
        );
    }

    #[test]
    fn the_log_written_last_is_shown() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::write(&old, "").unwrap();
        std::fs::write(&new, "").unwrap();
        let past = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(past)
            .unwrap();
        let missing = dir.path().join("c");
        assert_eq!(newest([old, new.clone(), missing.clone()]), Some(new));
        assert_eq!(newest([missing]), None);
    }
}
