//! `hq chrome-bridge`: Native Messaging stdio <-> Unix socket bridge and
//! Slice 0 spike probe server.
//!
//! Dispatched directly from `main()` before `.env`, config, or tracing setup so
//! stdout stays strictly 4-byte LE length-prefixed JSON when Chrome spawns it
//! as a Native Messaging host.

#[cfg(unix)]
pub fn run(args: impl Iterator<Item = String>) -> i32 {
    use hq_host::chrome_bridge::{ProbeServer, default_socket_path, run_stdio_bridge};
    use std::io::{self, BufRead};
    use std::path::PathBuf;
    use std::time::Duration;

    let mut serve = false;
    let mut socket_path: Option<PathBuf> = None;
    let mut iter = args.peekable();

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "serve" => serve = true,
            "--socket" => {
                let Some(val) = iter.next() else {
                    eprintln!("hq chrome-bridge: --socket requires a path");
                    return 2;
                };
                socket_path = Some(PathBuf::from(val));
            }
            s if s.starts_with("--socket=") => {
                socket_path = Some(PathBuf::from(&s["--socket=".len()..]));
            }
            // Chrome passes `chrome-extension://<id>/` as argv[1] on macOS/Linux.
            s if s.starts_with("chrome-extension://") || s.starts_with("--parent-window=") => {}
            "-h" | "--help" => {
                eprintln!(
                    "Usage:\n  hq chrome-bridge [--socket <path>]          Native Messaging stdio bridge (spawned by Chrome)\n  hq chrome-bridge serve [--socket <path>]    Run Slice 0 multi-profile Unix socket probe server"
                );
                return 0;
            }
            other => {
                eprintln!("hq chrome-bridge: unexpected argument: {other}");
                return 2;
            }
        }
    }

    let sock = socket_path.unwrap_or_else(default_socket_path);

    if !serve {
        return match run_stdio_bridge(&sock) {
            Ok(()) => 0,
            Err(err) => {
                eprintln!("hq chrome-bridge: {err}");
                1
            }
        };
    }

    let mut server = match ProbeServer::bind(sock.clone()) {
        Ok(s) => s,
        Err(err) => {
            eprintln!(
                "hq chrome-bridge serve: failed to bind {}: {err}",
                sock.display()
            );
            return 1;
        }
    };

    eprintln!(
        "hq chrome-bridge probe server listening on {} (mode 0600)",
        server.socket_path().display()
    );
    eprintln!("Commands: profiles | ping <profile_id> | probe <profile_id> <tab_id> | quit");

    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        let parts: Vec<&str> = line.split_whitespace().collect();
        match parts.as_slice() {
            [] => continue,
            ["quit" | "exit"] => break,
            ["profiles"] => {
                let list = server.profiles();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&list).unwrap_or_default()
                );
            }
            ["ping", profile_id] => match server.send_ping(profile_id, Duration::from_secs(5)) {
                Ok(reply) => println!("{reply}"),
                Err(err) => eprintln!("error: {err}"),
            },
            ["probe", profile_id, tab_id_str] => match tab_id_str.parse::<i64>() {
                Ok(tab_id) => {
                    match server.send_cdp_probe(profile_id, tab_id, Duration::from_secs(10)) {
                        Ok(reply) => println!(
                            "{}",
                            serde_json::to_string_pretty(&reply).unwrap_or_default()
                        ),
                        Err(err) => eprintln!("error: {err}"),
                    }
                }
                Err(_) => eprintln!("error: tab_id must be an integer"),
            },
            _ => eprintln!(
                "unknown command; try: profiles | ping <profile_id> | probe <profile_id> <tab_id> | quit"
            ),
        }
    }

    server.shutdown();
    0
}

#[cfg(not(unix))]
pub fn run(_args: impl Iterator<Item = String>) -> i32 {
    eprintln!("hq chrome-bridge is only supported on Unix platforms");
    2
}
