use anyhow::Result;
use hq_core::config::HqConfig;

use super::web::{Probe, probe};

/// The long-running parts of HQ: what each is called here and the command it runs as.
#[cfg(unix)]
const COMPONENTS: [(&str, &[&str]); 4] = [
    ("Daemon", &["start"]),
    ("Host", &["host", "serve"]),
    ("Bridge", &["bridge", "serve"]),
    ("Web", &["web"]),
];

/// `hq web` subcommands that exit at once; only the server itself is a running component.
#[cfg(unix)]
const SHORT_LIVED_WEB: [&str; 3] = ["status", "stop", "link"];

/// What answers on HQ's own port here, in the words `hq ps`, `hq status` and `hq doctor` share.
pub(super) async fn answering(config: &HqConfig) -> (Probe, String) {
    let port = config.ws_port;
    let probe = probe(([127, 0, 0, 1], port).into()).await;
    let said = match probe {
        Probe::Hq => format!("running, answers on port {port}"),
        Probe::Starting => format!("starting on port {port}, ready in a moment"),
        Probe::Other => format!("not answering: another program holds port {port}"),
        Probe::Free => format!("not running (nothing on port {port}; `hq start` starts it)"),
    };
    (probe, said)
}

/// Show the HQ processes running on this machine and whether the daemon answers.
pub async fn run(config: &HqConfig) -> Result<()> {
    println!("\nHQ on this machine\n");
    let (probe, said) = answering(config).await;

    #[cfg(unix)]
    {
        use super::processes;
        let running = processes::running();
        for (label, command) in COMPONENTS {
            let mut any = false;
            for process in running.iter().filter(|p| is_component(&p.words, command)) {
                any = true;
                println!(
                    "  {label:<8} PID {} (up {})",
                    process.pid,
                    processes::uptime(process.pid)
                );
            }
            // `hq start` serves the web page itself; `hq web` is only for a machine without it.
            if !any && label == "Web" && matches!(probe, Probe::Hq | Probe::Starting) {
                println!("  {label:<8} served by the daemon");
            } else if !any {
                println!("  {label:<8} not running");
            }
        }
    }
    #[cfg(not(unix))]
    println!(
        "  Process listing needs a Unix system; use `hq web status` and the health line below."
    );

    println!("\n  HQ is {said}\n");
    Ok(())
}

#[cfg(unix)]
fn is_component(words: &[String], command: &[&str]) -> bool {
    let starts = words.len() >= command.len() && words.iter().zip(command).all(|(w, c)| w == c);
    let next = words.get(command.len()).map_or("", String::as_str);
    starts && !(command == ["web"] && SHORT_LIVED_WEB.contains(&next))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn each_component_is_known_by_its_command() {
        let label = |line: &str| {
            let words: Vec<String> = line.split(' ').map(str::to_string).collect();
            COMPONENTS
                .iter()
                .find(|(_, command)| is_component(&words, command))
                .map(|(label, _)| *label)
        };
        for (line, expected) in [
            ("start all", Some("Daemon")),
            ("host serve --dir /x", Some("Host")),
            ("bridge serve", Some("Bridge")),
            ("web", Some("Web")),
            ("web --port 80", Some("Web")),
            ("web status", None),
            ("host status", None),
            ("search web", None),
        ] {
            assert_eq!(label(line), expected, "{line}");
        }
    }
}
