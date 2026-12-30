use anyhow::{Context, Result};
use clap::Parser;
use cli::{Cli, Commands};
#[cfg(test)]
use dispatch::{LiteRule, lite_rule};
use dispatch::{dispatch, run_chat};
use hq_core::config::HqConfig;
use tracing_subscriber::{EnvFilter, fmt};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod android_runtime;
mod cli;
mod commands;
mod dispatch;
mod lockbox_key;
mod log_redact;
mod own_log;
mod render;

fn main() -> Result<()> {
    hq_panics::end_the_process_unless_guarded();
    // The engine worker comes first, before any env file, config, tracing or runtime: it reads web
    // pages, so it gets none of HQ's state, and its stdout carries protocol lines only.
    if std::env::args().nth(1).as_deref() == Some("e2e-worker") {
        std::process::exit(commands::e2e_worker::run(std::env::args().skip(2)));
    }
    // HQ's coder on another computer, started the same way and for the same reason: its stdout
    // carries protocol lines, and it reads no config.
    if std::env::args().nth(1).as_deref() == Some("code-worker") {
        std::process::exit(commands::code_worker::run());
    }
    // Chrome Native Messaging host: stdout carries 4-byte LE length-prefixed JSON only.
    if std::env::args().nth(1).as_deref() == Some("chrome-bridge") {
        std::process::exit(commands::chrome_bridge::run(std::env::args().skip(2)));
    }
    // Reads one PDF from its input, for the reasons and in the way of the engine worker.
    if std::env::args().nth(1).as_deref() == Some(hq_convert::apart::COMMAND) {
        std::process::exit(hq_convert::apart::answer());
    }
    // The phone's voice, a program of its own beside the app: its stdout carries sound.
    #[cfg(feature = "speak")]
    if std::env::args().nth(1).as_deref() == Some(hq_phonon::COMMAND) {
        std::process::exit(hq_phonon::run(std::env::args().skip(2)));
    }
    hq_convert::apart::use_this_program();
    android_runtime::init();
    // Before any TLS client is built, in every command: the tree has both aws-lc-rs and ring, so rustls
    // cannot pick by itself, and only aws-lc-rs has the quantum-safe key agreement.
    hq_web::install_default_crypto_provider();
    lockbox_key::take_from_stdin();
    // Load .env files BEFORE spawning any tokio threads, so set_var is safe.
    // `update` and `update-db` run as root from a timer: a .env in the current
    // directory must not be able to redirect them.
    let privileged_command = matches!(
        std::env::args().nth(1).as_deref(),
        Some("update" | "update-db")
    );
    // An agent's hook runs inside its sandbox, where the user's env files and
    // config are unreadable on purpose; it needs neither. Nor does `host sign`, which `hq update`
    // runs on a build it has not installed yet and which must not read a config or env file
    // that could redirect it.
    let args: Vec<String> = std::env::args().skip(1).take(2).collect();
    let hook_command = matches!(args.as_slice(), [host, sub] if host == "host" && (sub == "report" || sub == "gate" || sub == "sign"));
    if !privileged_command && !hook_command {
        if let Ok(home) = std::env::var("HOME") {
            load_env_file(&std::path::PathBuf::from(home).join(".env.local"));
        }
        load_env_file(&std::path::PathBuf::from(".env.local"));
        load_env_file(&std::path::PathBuf::from(".env"));
    }
    apply_config_flag()?;
    apply_vault_flag();
    #[cfg(unix)]
    if !privileged_command && !hook_command {
        commands::host::guard_git();
    }
    hq_core::daemon_restart::process_started_at();

    let result = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(async_main());
    if result.is_ok() && hq_core::daemon_restart::restart_requested() {
        std::process::exit(hq_core::daemon_restart::RESTART_EXIT_CODE);
    }
    result
}

async fn async_main() -> Result<()> {
    init_tracing();
    commands::update::register_build_info();
    let cli = Cli::parse();

    // The updater runs as root from a systemd timer: it must not load the
    // vault config (and risk creating root-owned files under the vault).
    match cli.command {
        Some(Commands::Update(args)) => std::process::exit(commands::update::run(args).await),
        Some(Commands::UpdateDb { args }) => std::process::exit(commands::update::run_db(&args)),
        // `hq net` keeps its own files under ~/.hq/net and needs no vault or config.
        Some(Commands::Net { action, dir, spool }) => {
            return commands::net::run(action, dir, spool);
        }
        // `hq edge` reads only its own `edge:` section, and may run on a machine with no vault.
        Some(Commands::Edge { action }) => {
            return commands::edge::run(action).await;
        }
        _ => {}
    }
    // After the commands that may run as root, so no root-owned file appears in the user's folder.
    hq_panics::record_to(
        hq_core::config::HqConfig::hq_dir().join(hq_tools::kept::release::PANICS_FILE),
        &hq_tools::kept::release::own_build(),
    );

    // The host's hooks and ssh gate need no config, and the hooks run where the config is
    // unreadable. Failing there would let every command past the policy check. `sign` runs under `hq update`, where a Lite
    // profile or a bad config must not turn into a warning on every macOS update.
    if let Some(Commands::Host {
        sub,
        arg,
        dir,
        allow_unsandboxed,
        max_agents,
        max_starts,
        key,
        gate_key,
        from,
        port,
        unix,
        rest,
        addr,
    }) = &cli.command
        && matches!(
            sub.as_str(),
            "report"
                | "policy-check"
                | "gate"
                | "relay"
                | "sandbox-init"
                | "lockdown"
                | "unlock"
                | "screen-password"
                | "windows-screen"
                | "sign"
                | "reload"
                | "handoff-version"
        )
    {
        return commands::host::run(commands::host::HostArgs {
            sub: sub.clone(),
            arg: arg.clone(),
            addr: addr.clone(),
            dir: dir.clone(),
            allow_unsandboxed: *allow_unsandboxed,
            max_agents: *max_agents,
            max_starts: *max_starts,
            key: key.clone(),
            gate_key: gate_key.clone(),
            from: from.clone(),
            port: *port,
            unix: unix.clone(),
            rest: rest.clone(),
        })
        .await;
    }

    // `--config` was exported as HQ_CONFIG_PATH in main(), so this and every
    // other loader in the process read the same file.
    // Only the long-running servers repair the file: a one-off command run as root must not
    // write beside a config it does not own.
    if matches!(cli.command, Some(Commands::Start { .. } | Commands::Web(_))) {
        restore_broken_config();
    }
    let mut config = HqConfig::load().with_context(|| {
        format!(
            "HQ cannot use its config, {}. Fix what is named below; `hq start` goes back to the \
             last copy that worked, if there is one",
            HqConfig::config_read_path().display()
        )
    })?;
    if let Some(vault) = cli.vault {
        config.vault_path = vault.into();
    }
    lockbox_key::install();
    // Every command decides from this one config which built-in skills it offers.
    let unknown = hq_tools::skill_model::shipped::configure(&config);
    if !unknown.is_empty() {
        tracing::warn!(names = ?unknown, "skills.builtin.off names skills HQ does not ship; check the spelling");
    }

    let Some(command) = cli.command else {
        // Bare `hq` is chat, which Lite does not have.
        if config.profile.is_lite() {
            anyhow::bail!(
                "chat is not part of HQ Lite (profile: lite). Try `hq doctor --egress` or `hq web`."
            );
        }
        require_scaffolded_vault(&config);
        return run_chat(&config, None, false, None).await;
    };
    dispatch(command, &config).await
}

fn restore_broken_config() {
    match hq_core::config::recovery::recover_config(&HqConfig::config_file_path()) {
        Ok(Some(done)) => tracing::error!(
            error = %done.error,
            restored_from = %done.restored_from.display(),
            broken_copy = %done.broken_copy.display(),
            "config.yaml could not be loaded; restored an earlier copy. Recent settings changes may be lost"
        ),
        Ok(None) => {}
        Err(e) => tracing::warn!("could not check or restore config.yaml: {e}"),
    }
}

/// The value of `--config PATH` / `--config=PATH` in `args`, last one wins.
/// Read from the raw args because it has to happen before the runtime exists.
fn config_flag(args: &[String]) -> Option<String> {
    flag_value(args, "--config")
}

/// The value of `--vault PATH` / `--vault=PATH` in `args`, last one wins.
fn vault_flag(args: &[String]) -> Option<String> {
    flag_value(args, "--vault")
}

fn flag_value(args: &[String], name: &str) -> Option<String> {
    let with_equals = format!("{name}=");
    let mut found = None;
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--" {
            break;
        }
        if let Some(value) = arg.strip_prefix(&with_equals) {
            found = Some(value.to_string());
        } else if arg == name {
            found = iter.next().cloned();
        }
    }
    found
}

/// Exports `--vault` as HQ_VAULT_PATH, so a loader that reads the config again (the bridge's door
/// path is one) sees the same vault as the config `main` already holds.
fn apply_vault_flag() {
    let Some(raw) = vault_flag(&std::env::args().collect::<Vec<_>>()) else {
        return;
    };
    // SAFETY: called from main() before the tokio runtime is built, so no other threads exist yet.
    unsafe { std::env::set_var("HQ_VAULT_PATH", raw) };
}

/// Make `--config` authoritative: it must name an existing file, and it is
/// exported as HQ_CONFIG_PATH so `HqConfig::load()`, the cwd deny list, the web
/// server's per-turn loads and `hq doctor` all read that file. Called from
/// `main()` before any thread exists.
fn apply_config_flag() -> Result<()> {
    let Some(raw) = config_flag(&std::env::args().collect::<Vec<_>>()) else {
        return Ok(());
    };
    let path = std::path::absolute(&raw)?;
    if !path.is_file() {
        anyhow::bail!("--config {raw}: no such file");
    }
    // SAFETY: called from main() before the tokio runtime is built, so no other threads exist yet.
    unsafe { std::env::set_var("HQ_CONFIG_PATH", &path) };
    Ok(())
}

/// The log filter `hq edge` starts with: its own messages at info, the transport libraries at
/// warn, because they log full device endpoint ids otherwise.
const EDGE_LOG_FILTER: &str = "info,iroh=warn,iroh_relay=warn,iroh_base=warn,noq=warn,noq_proto=warn,portmapper=warn,tokio_rustls_acme=warn";

/// The log filter `hq bridge serve` starts with. A computer behind a NAT that gives a different
/// outside address per destination makes iroh's network report warn "IPv4 address detected by QAD
/// varies by destination" every few seconds: 235,000 of the 265,000 lines in one Mac's bridge log
/// in seven weeks, burying the forward and pairing lines that matter. It is a fact about the
/// network, not about the bridge, and a path through a relay works regardless.
///
/// `iroh::protocol` and `iroh::socket` say several times a minute that a late duplicate packet of a
/// connection already over was dropped, or that its last path could not be closed twice; the relay
/// actor says each time it prefers another relay. None of them means anything is wrong.
const BRIDGE_SERVE_LOG_FILTER: &str = "info,iroh::net_report=error,iroh::protocol=error,\
     iroh::socket::remote_map=error,iroh::socket::transports::relay=warn";

/// The log filter of everything else that a person types or a program reads: only what went wrong.
/// "database opened" and the migrations of a fresh one say nothing to somebody who searched a note.
const COMMAND_LOG_FILTER: &str = "warn";

/// What these arguments log, and whether to standard output.
///
/// A service logs at info on standard output, which its service manager keeps. Every other command
/// prints its own answer there, for a person or for a program to read, so its log is warnings only
/// and goes to standard error. Read from the raw arguments because tracing must be set up before
/// clap parses them.
fn log_plan(args: &[String]) -> (&'static str, bool) {
    let words = own_log::words(args);
    let word = |n: usize| words.get(n).copied();
    if own_log::is_service(args) {
        let bridge = word(0) == Some("bridge");
        return (
            if bridge {
                BRIDGE_SERVE_LOG_FILTER
            } else {
                "info"
            },
            true,
        );
    }
    match (word(0), word(1)) {
        // iroh logs full endpoint ids at info; the edge keeps them out of its log unless asked.
        (Some("edge"), Some("run")) => (EDGE_LOG_FILTER, true),
        // Run by a service manager's timer, whose journal is the only place to look afterwards.
        (Some("update" | "update-db" | "self-apply" | "notify-restart"), _) => ("info", true),
        // Standard output carries JSON-RPC, and the client keeps standard error as its log.
        (Some("mcp-serve"), _) => ("info", false),
        // A log line would land in the middle of the conversation on the screen.
        (None | Some("chat"), _) => ("off", false),
        // The tunnel peer runs as a child whose output nobody may be reading; it reports through
        // its status file and event log, and a pipe nobody drains would block it once it filled.
        (Some("net"), _) if words.contains(&"tunnel") && words.contains(&"run") => ("off", false),
        _ => (COMMAND_LOG_FILTER, false),
    }
}

fn init_tracing() {
    use std::io::IsTerminal;
    let args: Vec<String> = std::env::args().collect();
    if own_log::is_service(&args) {
        own_log::trim();
    }
    let (default_level, to_stdout) = log_plan(&args);
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_level));
    // Colour codes in a log file only make it larger and harder to search.
    if to_stdout {
        fmt()
            .with_env_filter(filter)
            .with_target(false)
            .with_ansi(std::io::stdout().is_terminal())
            .with_writer(log_redact::Redacting::new(log_redact::Stdout))
            .init();
    } else {
        fmt()
            .with_env_filter(filter)
            .with_target(false)
            .with_ansi(std::io::stderr().is_terminal())
            .with_writer(log_redact::Redacting::new(log_redact::Stderr))
            .init();
    }
}

/// Bare `hq` defaults to chat, and only that implicit default is gated; an
/// explicit command (including `hq chat`) runs and fails with its own message.
/// Without this, an unscaffolded vault gets a silent `create_dir_all` and the
/// user lands in chat against nothing, never told `hq install` was needed.
fn require_scaffolded_vault(config: &HqConfig) {
    if commands::health::vault_in_use(&config.vault_path) {
        return;
    }
    eprintln!();
    eprintln!("  No vault found at {}", config.vault_path.display());
    eprintln!("  Run `hq install` first to set it up.");
    eprintln!();
    std::process::exit(1);
}

/// Load environment variables from a file (simple .env format).
/// Only sets vars that are not already set in the environment.
fn load_env_file(path: &std::path::Path) {
    let content = match std::fs::read_to_string(path) {
        Ok(c) => c,
        Err(_) => return,
    };
    for line in content.lines() {
        let line = line.trim();
        // Skip comments and empty lines
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Parse KEY=VALUE (with optional `export` prefix and quotes)
        let line = line.strip_prefix("export ").unwrap_or(line);
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim();
            let value = value.trim();
            // Strip surrounding quotes
            let value = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                .unwrap_or(value);
            // Only set if not already in environment.
            // SAFETY: called from main() before the tokio runtime is built,
            // so no other threads exist yet.
            if std::env::var(key).is_err() {
                unsafe { std::env::set_var(key, value) };
            }
        }
    }
}

/// Parses a command line the way the tests need to: building the whole command tree in a debug
/// build outgrows a test thread's 2 MB. The program's own main thread has 8 MB (`.cargo/config.toml`
/// asks for it on Windows).
#[cfg(test)]
fn parse_line<I>(argv: I) -> Result<Cli, clap::Error>
where
    I: IntoIterator,
    I::Item: Into<std::ffi::OsString> + Clone,
{
    let argv: Vec<std::ffi::OsString> = argv.into_iter().map(Into::into).collect();
    let thread = std::thread::Builder::new().stack_size(8 * 1024 * 1024);
    let parse = move || <Cli as Parser>::try_parse_from(argv);
    thread.spawn(parse).unwrap().join().unwrap()
}

#[cfg(test)]
mod config_flag_tests {
    use super::{config_flag, vault_flag};

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn finds_both_spellings_and_stops_at_double_dash() {
        assert_eq!(
            config_flag(&args(&["hq", "--config", "/a.yaml", "doctor"])).as_deref(),
            Some("/a.yaml")
        );
        assert_eq!(
            config_flag(&args(&["hq", "doctor", "--config=/b.yaml"])).as_deref(),
            Some("/b.yaml")
        );
        assert_eq!(
            config_flag(&args(&["hq", "chat", "--", "--config", "/c.yaml"])),
            None
        );
        assert_eq!(config_flag(&args(&["hq", "doctor"])), None);
    }

    #[test]
    fn the_vault_flag_is_read_like_the_config_flag() {
        assert_eq!(
            vault_flag(&args(&["hq", "bridge", "serve", "--vault", "/v"])).as_deref(),
            Some("/v")
        );
        assert_eq!(
            vault_flag(&args(&["hq", "--vault=/w", "web"])).as_deref(),
            Some("/w")
        );
        assert_eq!(
            vault_flag(&args(&["hq", "chat", "--", "--vault", "/x"])),
            None
        );
        assert_eq!(vault_flag(&args(&["hq", "--config", "/c.yaml"])), None);
    }
}

#[cfg(test)]
mod lite_rule_tests {
    use super::{LiteRule, lite_rule, parse_line};

    fn rule(argv: &[&str]) -> &'static str {
        let words = std::iter::once("hq").chain(argv.iter().copied());
        let cli = parse_line(words).unwrap();
        match lite_rule(&cli.command.expect("a subcommand")) {
            LiteRule::Open => "open",
            LiteRule::NotInLite => "not-in-lite",
            LiteRule::Checked => "checked",
        }
    }

    #[test]
    fn commands_that_serve_run_a_daemon_or_call_out_are_checked() {
        for argv in [
            &["start"][..],
            &["start", "all"],
            &["daemon", "run"],
            &["mcp-serve"],
            &["web"],
            &["web", "--detach"],
            &["reindex"],
            &["memory", "stats"],
            &["pair"],
            &["doctor"],
            &["usage"],
        ] {
            assert_eq!(rule(argv), "checked", "{argv:?}");
        }
    }

    #[test]
    fn chat_sessions_and_hosts_are_not_in_lite() {
        for argv in [
            &["chat"][..],
            &["sessions", "list"],
            &["host", "status"],
            &["agents", "list"],
            &["models"],
        ] {
            assert_eq!(rule(argv), "not-in-lite", "{argv:?}");
        }
    }

    #[test]
    fn diagnostics_configuration_and_process_control_always_run() {
        for argv in [
            &["doctor", "--egress"][..],
            &["config"],
            &["env"],
            &["copilot", "link"],
            &["autostart", "status"],
            &["lite", "export", "x"],
            &["backup", "keygen", "x"],
            &["backup", "verify", "x"],
            &["restore", "x", "--into", "y"],
            &["suite", "measure", "x"],
            &["suite", "jobs"],
            &["doctor", "--windows"],
            &["uninstall", "lite"],
            &["task", "list"],
            &["search", "x", "--json"],
            &["mcp", "install"],
            &["mcp", "status"],
            &["status"],
            &["stop"],
            &["web", "status"],
            &["web", "stop"],
            &["vault", "list"],
            &["search", "tasks"],
            &["version"],
        ] {
            assert_eq!(rule(argv), "open", "{argv:?}");
        }
    }
}

#[cfg(test)]
mod mcp_args_tests {
    use super::{Commands, parse_line};

    #[test]
    fn bare_hq_mcp_only_reports_and_install_has_to_be_asked_for() {
        let sub_of = |argv: &[&str]| match parse_line(argv).unwrap().command {
            Some(Commands::Mcp { sub, .. }) => sub,
            _ => panic!("not the mcp command"),
        };
        assert_eq!(sub_of(&["hq", "mcp"]), "status");
        assert_eq!(sub_of(&["hq", "mcp", "install"]), "install");
    }

    #[test]
    fn a_part_of_hq_that_does_not_exist_is_refused_before_anything_stops() {
        for verb in ["start", "stop", "restart"] {
            for part in ["all", "daemon", "relay", "discord", "telegram"] {
                assert!(parse_line(["hq", verb, part]).is_ok(), "{verb} {part}");
            }
            assert!(parse_line(["hq", verb]).is_ok(), "{verb}");
            assert!(parse_line(["hq", verb, "deamon"]).is_err(), "{verb}");
        }
    }
}

#[cfg(test)]
mod net_args_tests {
    use super::parse_line;

    #[cfg(all(unix, feature = "bridge"))]
    #[test]
    fn bridge_commands_parse_and_no_option_takes_a_secret_or_a_code() {
        for argv in [
            &["hq", "bridge", "pair"][..],
            &[
                "hq",
                "bridge",
                "pair",
                "--ttl",
                "60",
                "--relay",
                "none",
                "--no-addrs",
            ],
            &[
                "hq",
                "bridge",
                "join",
                "hqpair://ticket/AAAA",
                "--bind",
                "127.0.0.1:0",
            ],
            &["hq", "bridge", "join", "-"],
            &["hq", "join", "hqpair://ticket/AAAA"],
            &["hq", "join", "--relay", "none", "--name", "laptop"],
            &["hq", "bridge", "join"],
            &["hq", "bridge", "serve"],
            &["hq", "bridge", "run"],
            &[
                "hq",
                "bridge",
                "run",
                "--relay",
                "none",
                "--name",
                "phone",
                "--no-addrs",
            ],
            &["hq", "bridge", "ping", "abcd", "--count", "3"],
            &["hq", "bridge", "peers", "--all", "--json"],
            &["hq", "bridge", "revoke", "abcd"],
        ] {
            assert!(parse_line(argv).is_ok(), "{argv:?}");
        }
        // The one-time code travels only inside the link, never as its own option, and pairing
        // cannot be answered from the command line: the digits are typed at the prompt.
        for argv in [
            &["hq", "bridge", "pair", "--code", "x"][..],
            &["hq", "bridge", "run", "--digits", "123456"],
            &["hq", "bridge", "pair", "--auto-accept"],
            &["hq", "bridge", "pair", "--ttl", "99999999999"],
            &["hq", "bridge", "pair", "--ttl", "1"],
            &["hq", "bridge", "join", "--digits", "123456", "x"],
            &["hq", "join", "--digits", "123456", "x"],
            &["hq", "join", "--auto-accept", "x"],
        ] {
            assert!(parse_line(argv).is_err(), "{argv:?}");
        }
    }

    #[cfg(all(unix, feature = "bridge"))]
    #[test]
    fn claude_commands_take_an_optional_hub_name_and_no_key() {
        for ok in [
            &["hq", "claude", "add"][..],
            &["hq", "claude", "status", "phone"],
            &["hq", "claude", "remove", "phone"],
        ] {
            assert!(parse_line(ok).is_ok(), "{ok:?}");
        }
        for bad in [
            &["hq", "claude"][..],
            &["hq", "claude", "add", "--key", "x"],
            &["hq", "claude", "add", "a", "b"],
        ] {
            assert!(parse_line(bad).is_err(), "{bad:?}");
        }
    }

    #[cfg(all(unix, feature = "tunnel"))]
    #[test]
    fn tunnel_commands_parse_and_nothing_takes_a_key_on_the_command_line() {
        let parse = |args: &[&str]| {
            let mut argv = vec!["hq", "net", "tunnel"];
            argv.extend_from_slice(args);
            parse_line(argv)
        };
        for ok in [
            &["keygen"][..],
            &["keygen", "--stdout"],
            &["import", "--confirm-hub", "k"],
            &["import", "join.txt"],
            &["check"],
            &["--tunnel-dir", "d", "run"],
            &["run", "--tunnel-dir", "d"],
            &["run", "--key-file", "k", "--no-control"],
            &["status", "--json"],
        ] {
            assert!(parse(ok).is_ok(), "{ok:?}");
        }
        for bad in [
            &["run", "--key", "x"][..],
            &["run", "--private-key", "x"],
            &["run", "--secret", "x"],
            &["import", "--private-key", "x"],
            &["keygen", "--private-key", "x"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn peer_add_parses_a_keepalive_as_whole_seconds_and_leaves_the_range_to_add_peer() {
        let parse = |keepalive: &str| {
            let argv = [
                "hq",
                "net",
                "peer",
                "add",
                "pixel",
                "--pubkey",
                "k",
                "--keepalive",
                keepalive,
            ];
            parse_line(argv)
        };
        for ok in ["0", "25", "65535"] {
            assert!(parse(ok).is_ok(), "{ok}");
        }
        for bad in ["-1", "65536", "x", ""] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod log_plan_tests {
    use super::{BRIDGE_SERVE_LOG_FILTER, COMMAND_LOG_FILTER, EDGE_LOG_FILTER, log_plan};
    use std::sync::{Arc, Mutex};
    use tracing_subscriber::{EnvFilter, fmt};

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> fmt::MakeWriter<'a> for Sink {
        type Writer = Sink;
        fn make_writer(&'a self) -> Sink {
            self.clone()
        }
    }

    #[test]
    fn the_nat_warning_is_quiet_and_everything_else_still_speaks() {
        let sink = Sink::default();
        let subscriber = fmt()
            .with_env_filter(EnvFilter::new(BRIDGE_SERVE_LOG_FILTER))
            .with_writer(sink.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(target: "iroh::net_report::report", "IPv4 address detected by QAD varies by destination");
            tracing::warn!(target: "iroh::socket", "a path closed");
            tracing::warn!(target: "hq_bridge::services", "bridge forward: the peer did not answer");
        });
        let out = String::from_utf8(sink.0.lock().unwrap().clone()).unwrap();
        assert!(!out.contains("varies by destination"), "{out}");
        assert!(out.contains("a path closed"), "{out}");
        assert!(out.contains("the peer did not answer"), "{out}");
    }

    #[test]
    fn only_a_service_logs_where_a_command_prints_its_answer() {
        let plan = |line: &str| {
            let args: Vec<String> = line.split(' ').map(str::to_string).collect();
            log_plan(&args)
        };
        for line in [
            "hq start all",
            "hq --config c start",
            "hq host serve",
            "hq web",
        ] {
            assert_eq!(plan(line), ("info", true), "{line}");
        }
        assert_eq!(plan("hq bridge serve"), (BRIDGE_SERVE_LOG_FILTER, true));
        assert_eq!(plan("hq edge run"), (EDGE_LOG_FILTER, true));
        assert_eq!(plan("hq mcp-serve"), ("info", false));
        for line in ["hq", "hq chat", "hq net tunnel run"] {
            assert_eq!(plan(line), ("off", false), "{line}");
        }
        for line in [
            "hq search chat",
            "hq bridge run",
            "hq bridge peers",
            "hq backup phrase --key-out k",
            "hq web status",
            "hq vault list",
            "hq task list --json",
            "hq edge id",
        ] {
            assert_eq!(plan(line), (COMMAND_LOG_FILTER, false), "{line}");
        }
    }
}
