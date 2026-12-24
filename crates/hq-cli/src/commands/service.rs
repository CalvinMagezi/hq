use anyhow::Result;
use hq_core::config::HqConfig;

/// Install/uninstall/status for launchd (macOS) or systemd (Linux) service daemons.
pub async fn run(_config: &HqConfig, sub: &str, target: &str) -> Result<()> {
    match sub {
        "install" => install(target).await,
        "uninstall" => uninstall(target).await,
        "status" => status(target).await,
        other => {
            println!("Usage: hq service <install|uninstall|status> [target]");
            println!("  Targets: all, relay, daemon");
            super::unknown_unless_help(other)
        }
    }
}

/// Stops what the service manager runs of `component`, so it does not start it again at once.
/// Returns how many services that was.
pub(crate) fn stop_running(component: &str) -> Result<u32> {
    #[cfg(target_os = "linux")]
    return linux::stop(component);
    #[cfg(target_os = "macos")]
    return macos::stop(component);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = component;
        Ok(0)
    }
}

/// Restarts `component` through the service manager, if that is what runs it here. A copy started
/// beside a managed one would fight it for the port and the vault.
pub(crate) async fn restart_running(component: &str) -> Result<bool> {
    #[cfg(target_os = "linux")]
    return linux::restart(component);
    #[cfg(target_os = "macos")]
    return macos::restart(component).await;
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = component;
        Ok(false)
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use anyhow::{Context, Result, bail};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// The unit a server install runs everything under, and the user units `hq service install`
    /// writes, each with the component it runs.
    const UNITS: [(&[&str], &str, &str); 3] = [
        (&[], "hq.service", "all"),
        (&["--user"], "agent-hq-daemon.service", "daemon"),
        (&["--user"], "agent-hq-relay.service", "relay"),
    ];

    type Unit = (&'static [&'static str], &'static str);

    fn active(component: &str) -> Vec<Unit> {
        UNITS
            .into_iter()
            .filter(|(_, _, runs)| component == "all" || component == *runs)
            .filter(|(scope, unit, _)| {
                Command::new("systemctl")
                    .args(*scope)
                    .args(["is-active", "--quiet", unit])
                    .output()
                    .is_ok_and(|o| o.status.success())
            })
            .map(|(scope, unit, _)| (scope, unit))
            .collect()
    }

    fn systemctl((scope, unit): Unit, verb: &str) -> Result<()> {
        let status = Command::new("systemctl")
            .args(scope)
            .args(["--no-ask-password", verb, unit])
            .status()
            .context("running systemctl")?;
        if !status.success() {
            let sudo = if scope.is_empty() { "sudo " } else { "" };
            let scope = scope.join(" ");
            let scope = if scope.is_empty() { scope } else { scope + " " };
            bail!("systemd runs HQ here and refused; run `{sudo}systemctl {scope}{verb} {unit}`");
        }
        Ok(())
    }

    pub(super) fn stop(component: &str) -> Result<u32> {
        let units = active(component);
        for unit in &units {
            systemctl(*unit, "stop")?;
            println!("Stopped {} (systemd)", unit.1);
        }
        Ok(units.len() as u32)
    }

    pub(super) fn restart(component: &str) -> Result<bool> {
        let units = active(component);
        for unit in &units {
            systemctl(*unit, "restart")?;
            println!("Restarted {} (systemd)", unit.1);
        }
        Ok(!units.is_empty())
    }

    fn unit_text(component: &str, hq: &Path) -> String {
        // Quoted, and `%` doubled: systemd splits on spaces and reads `%` as its own.
        let hq = hq.display().to_string().replace('%', "%%");
        format!(
            "[Unit]\nDescription=Agent HQ - {component}\nAfter=network.target\n\n\
             [Service]\nType=simple\nRestart=on-failure\nRestartSec=5\n\
             ExecStart=\"{hq}\" start {component}\n\n\
             [Install]\nWantedBy=default.target\n"
        )
    }

    pub(super) fn install(target: &str) -> Result<()> {
        let components = match target {
            "all" => vec!["daemon", "relay"],
            "daemon" | "relay" => vec![target],
            _ => bail!("`{target}` is not a service; use all, daemon or relay"),
        };
        let folder: PathBuf = dirs::home_dir()
            .context("this account has no home folder")?
            .join(".config/systemd/user");
        std::fs::create_dir_all(&folder)?;
        let hq = std::env::current_exe()?;
        for component in components {
            let unit = format!("agent-hq-{component}.service");
            let path = folder.join(&unit);
            std::fs::write(&path, unit_text(component, &hq))?;
            println!("  Installed: {}", path.display());
            for args in [&["daemon-reload"][..], &["enable", "--now", &unit]] {
                let said = Command::new("systemctl")
                    .arg("--user")
                    .args(args)
                    .output()
                    .context("the service is written, but systemd is not here to run it")?;
                if !said.status.success() {
                    bail!(
                        "the service is written, but systemd did not start it: {}",
                        String::from_utf8_lossy(&said.stderr).trim()
                    );
                }
            }
        }
        println!("  They stop when you sign out. To keep them running: loginctl enable-linger");
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn a_unit_starts_hq_from_a_path_with_a_space_or_a_percent_sign() {
            let text = super::unit_text("daemon", "/opt/my tools/50%/hq".as_ref());
            assert!(
                text.contains("\nExecStart=\"/opt/my tools/50%%/hq\" start daemon\n"),
                "{text}"
            );
        }

        #[test]
        fn only_the_known_services_are_installed() {
            let refused = super::install("demon").unwrap_err().to_string();
            assert!(refused.contains("daemon or relay"), "{refused}");
        }
    }
}

async fn install(target: &str) -> Result<()> {
    // The standalone agent worker is retired; uninstall still accepts it to clean up old units.
    if target == "agent" {
        anyhow::bail!(
            "the agent component is retired; use `hq service install all` (daemon and relay)"
        );
    }
    println!("Installing service daemons for: {target}\n");

    #[cfg(target_os = "macos")]
    macos::install(target).await?;

    #[cfg(target_os = "linux")]
    linux::install(target)?;

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        println!("Service installation not supported on this platform.");
        println!("Run services manually with: hq start {target}");
    }

    Ok(())
}

async fn uninstall(target: &str) -> Result<()> {
    println!("Uninstalling service daemons for: {target}\n");

    #[cfg(target_os = "linux")]
    {
        let systemd_dir = dirs::home_dir()
            .unwrap_or_default()
            .join(".config/systemd/user");

        let targets = match target {
            "all" => vec!["agent", "daemon", "relay"],
            other => vec![other],
        };

        for t in &targets {
            let unit_name = format!("agent-hq-{}.service", t);
            let unit_path = systemd_dir.join(&unit_name);

            let _ = std::process::Command::new("systemctl")
                .args(["--user", "disable", "--now", &unit_name])
                .output();

            if unit_path.exists() {
                std::fs::remove_file(&unit_path)?;
                println!("  Removed: {}", unit_path.display());
            }
        }

        let _ = std::process::Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();
    }

    #[cfg(target_os = "macos")]
    macos::uninstall(target)?;

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = target;
        println!("Service uninstall not supported on this platform.");
    }

    Ok(())
}

async fn status(target: &str) -> Result<()> {
    println!("Service status for: {target}\n");

    #[cfg(target_os = "linux")]
    {
        let targets = match target {
            "all" => vec!["daemon", "relay"],
            other => vec![other],
        };

        for t in &targets {
            let unit_name = format!("agent-hq-{}.service", t);
            match std::process::Command::new("systemctl")
                .args(["--user", "is-active", &unit_name])
                .output()
            {
                Ok(output) => {
                    let state = String::from_utf8_lossy(&output.stdout).trim().to_string();
                    // Without a user session systemd answers on standard error only.
                    let state = if state.is_empty() {
                        "not known (systemd did not answer)"
                    } else {
                        &state
                    };
                    println!("  {unit_name}: {state}");
                }
                Err(_) => println!("  {unit_name}: unknown"),
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        let _ = target;
        macos::status().await;
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = target;
        println!("  Service status needs systemd (Linux) or launchd (macOS).");
    }

    Ok(())
}

/// The daemon as a LaunchAgent: one job running `hq start all`, under the label and log names
/// `scripts/install-hq.sh` and `scripts/install-launchagent.sh` already use.
#[cfg(target_os = "macos")]
mod macos {
    use std::path::PathBuf;
    use std::time::Duration;

    use anyhow::{Result, bail};

    use crate::commands::host_install::{
        LaunchAgent, home, reload_launch_agent, unload_launch_agent, user_domain,
    };
    use crate::commands::{processes, stop::PATIENCE};

    const LABEL: &str = "com.agent-hq.hq-all";
    /// Plists older releases named per component.
    const LEGACY_TARGETS: &[&str] = &["agent", "daemon", "relay"];
    const HEALTH_WAIT: Duration = Duration::from_secs(30);
    const HEALTH_POLL: Duration = Duration::from_secs(1);

    fn logs() -> PathBuf {
        dirs::home_dir().unwrap_or_default().join("Library/Logs")
    }

    fn agent() -> LaunchAgent<'static> {
        LaunchAgent {
            label: LABEL,
            args: &["start", "all"],
            stdout: crate::commands::logs::daemon_log(),
            stderr: logs().join("hq-agent.error.log"),
            interval_secs: None,
        }
    }

    fn port() -> u16 {
        hq_core::config::HqConfig::load()
            .map(|c| c.ws_port)
            .unwrap_or(5678)
    }

    fn health_url() -> String {
        format!("http://127.0.0.1:{}/health", port())
    }

    async fn healthy() -> bool {
        use crate::commands::web::{Probe, probe};
        matches!(probe(([127, 0, 0, 1], port()).into()).await, Probe::Hq)
    }

    pub(super) async fn install(target: &str) -> Result<()> {
        if !matches!(target, "all" | "daemon") {
            bail!(
                "on macOS the daemon and relays run as one LaunchAgent (`hq start all`); run `hq service install`"
            );
        }
        stop_unmanaged_daemons();
        let plist = agent().install()?;
        println!("  Installed: {}", plist.display());
        wait_until_up().await;
        Ok(())
    }

    /// The one job runs every component, so it is what stops for `all` and for the daemon.
    fn is_the_job(component: &str) -> bool {
        matches!(component, "all" | "daemon")
    }

    pub(super) fn stop(component: &str) -> Result<u32> {
        if !is_the_job(component) || launchd_state().is_none() {
            return Ok(0);
        }
        unload_launch_agent(&user_domain()?, LABEL);
        println!(
            "Stopped {LABEL} (launchd). It starts again when you sign in, or with `hq restart`."
        );
        Ok(1)
    }

    pub(super) async fn restart(component: &str) -> Result<bool> {
        let plist = agent().plist_path(&home()?);
        if !is_the_job(component) || !plist.exists() {
            return Ok(false);
        }
        stop_unmanaged_daemons();
        reload_launch_agent(&user_domain()?, LABEL, &plist)?;
        println!("Restarted {LABEL} (launchd)");
        wait_until_up().await;
        Ok(true)
    }

    async fn wait_until_up() {
        let deadline = std::time::Instant::now() + HEALTH_WAIT;
        while std::time::Instant::now() < deadline {
            if healthy().await {
                println!("  Daemon up at {}", health_url());
                println!("  Logs: {}", crate::commands::logs::daemon_log().display());
                return;
            }
            tokio::time::sleep(HEALTH_POLL).await;
        }
        println!(
            "  The LaunchAgent is loaded but {} did not answer within {}s; see `hq service status` and {}",
            health_url(),
            HEALTH_WAIT.as_secs(),
            logs().join("hq-agent.error.log").display()
        );
    }

    /// Stop every `hq start all` launchd does not own, so the job is not left fighting a
    /// hand-started daemon for the port.
    fn stop_unmanaged_daemons() {
        let managed = launchd_state().and_then(|(_, pid)| pid);
        for process in processes::running() {
            let ours = Some(process.pid.to_string()) == managed;
            if process.component() == Some("all") && !ours {
                println!(
                    "  Stopping hq started outside launchd (pid {})",
                    process.pid
                );
                processes::end(process.pid, PATIENCE);
            }
        }
    }

    pub(super) fn uninstall(target: &str) -> Result<()> {
        let _ = target;
        if agent().uninstall()? {
            println!(
                "  Removed: {}",
                agent()
                    .plist_path(&dirs::home_dir().unwrap_or_default())
                    .display()
            );
        }
        for legacy in LEGACY_TARGETS {
            let label = format!("com.agent-hq.{legacy}");
            let old = LaunchAgent {
                label: &label,
                args: &[],
                stdout: PathBuf::new(),
                stderr: PathBuf::new(),
                interval_secs: None,
            };
            if old.uninstall()? {
                println!("  Removed: {label}.plist");
            }
        }
        Ok(())
    }

    /// `state` and `pid` from `launchctl print`, which has no stable machine-readable form.
    fn launchd_state() -> Option<(String, Option<String>)> {
        let out = std::process::Command::new("launchctl")
            .args(["print", &format!("{}/{LABEL}", user_domain().ok()?)])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let field = |name: &str| {
            text.lines().map(str::trim).find_map(|l| {
                l.strip_prefix(name)?
                    .strip_prefix(" = ")
                    .map(str::to_string)
            })
        };
        Some((field("state")?, field("pid")))
    }

    pub(super) async fn status() {
        match launchd_state() {
            Some((state, pid)) => println!(
                "  {LABEL}: {state}{}",
                pid.map(|p| format!(" (pid {p})")).unwrap_or_default()
            ),
            None => println!("  {LABEL}: not installed (run `hq service install`)"),
        }
        let health = if healthy().await {
            "answering"
        } else {
            "not answering"
        };
        println!("  {}: {health}", health_url());
    }
}
