//! Stops the running HQ components.

use std::time::Duration;

use anyhow::Result;
use hq_core::config::HqConfig;

use super::processes::{self, Running};
use super::service;

/// How long HQ gets to finish what it is writing before it is ended.
pub(crate) const PATIENCE: Duration = Duration::from_secs(10);

/// Stop running HQ components.
pub async fn run(config: &HqConfig, component: &str) -> Result<()> {
    stop(config, component, PATIENCE)
}

/// Stops `component` ("all" for every one), giving each `patience` to finish.
pub(crate) fn stop(config: &HqConfig, component: &str, patience: Duration) -> Result<()> {
    // First the service manager's own, which would start a stopped one again.
    let mut stopped = service::stop_running(component)?;
    let mut found = processes::running();
    found.retain(|p| is_target(p, component));
    if component == "all" {
        found.extend(web_server_on(config.ws_port));
    }
    for Running { pid, words } in &found {
        let by_itself = processes::end(*pid, patience);
        println!(
            "Stopped `hq {}` (PID {pid}){}",
            words.join(" "),
            if by_itself {
                String::new()
            } else {
                format!(", which had not finished after {} s", patience.as_secs())
            }
        );
        stopped += 1;
    }
    if stopped == 0 {
        println!("No HQ processes were running.");
    }
    Ok(())
}

fn is_target(process: &Running, component: &str) -> bool {
    process
        .component()
        .is_some_and(|c| component == "all" || c == component)
}

/// A `hq web` listening on `port`. Only the listener: a browser with HQ open has the port on its
/// connections too, and so has the bridge that carries a phone's HQ here.
fn web_server_on(port: u16) -> Option<Running> {
    let out = std::process::Command::new("lsof")
        .args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-t"])
        .output()
        .ok()?;
    let listeners: Vec<u32> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .collect();
    processes::running()
        .into_iter()
        .find(|p| p.runs("web") && listeners.contains(&p.pid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_component_stops_itself_and_all_stops_every_one() {
        let process = |line: &str| Running {
            pid: 1,
            words: line.split(' ').map(str::to_string).collect(),
        };
        assert!(is_target(&process("start all"), "all"));
        assert!(is_target(&process("start"), "all"));
        assert!(is_target(&process("start relay"), "all"));
        assert!(is_target(&process("start relay"), "relay"));
        assert!(!is_target(&process("start all"), "relay"));
        assert!(!is_target(&process("bridge serve"), "all"));
        assert!(!is_target(&process("host serve"), "all"));
        assert!(!is_target(&process("web"), "all"));
    }
}
