use anyhow::Result;
use hq_core::config::HqConfig;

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

/// Show the HQ processes running on this machine and whether the daemon answers.
pub async fn run(config: &HqConfig) -> Result<()> {
    println!("\nHQ on this machine\n");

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
            if !any {
                println!("  {label:<8} not running");
            }
        }
    }
    #[cfg(not(unix))]
    println!(
        "  Process listing needs a Unix system; use `hq web status` and the health line below."
    );

    let url = format!("http://127.0.0.1:{}/health", config.ws_port);
    let answering = reqwest::get(&url)
        .await
        .is_ok_and(|r| r.status().is_success());
    let state = if answering {
        "answering"
    } else {
        "not answering"
    };
    println!("\n  {url}: {state}\n");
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
