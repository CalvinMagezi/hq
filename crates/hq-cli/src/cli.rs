//! The command line: arguments and subcommands, as `clap` reads them.

use clap::{Parser, Subcommand};
use std::path::PathBuf;

use crate::commands;
use crate::commands::adoption::OffersAction;
use crate::commands::backup::{BackupCommand, RestoreArgs};
use crate::commands::connector::ConnectorAction;
use crate::commands::edge::EdgeAction;
use crate::commands::net::NetAction;
use crate::commands::principal::PrincipalAction;
use crate::commands::queue::QueueAction;
use crate::commands::skills::SkillsAction;

const EDGE_HELP: &str = "Run a blind public forwarder so a device that cannot be reached from the internet (a phone) can answer HTTPS on a name you own.

The edge listens on one TCP port (443). It reads only the server name in each TLS ClientHello, never decrypts, and passes the bytes to the device registered under that name over an iroh stream. The device ends TLS. A name that belongs to no registered device is closed with no answer.

Run it on a public machine you control, off by default. Set in config.yaml:

  edge:
    enabled: true
    domain: edge.example.com      # point *.edge.example.com at this machine
    relay:                        # optional: host an iroh relay for the household
      enabled: false
      hostname: relay.edge.example.com
      acme_email: you@example.com

Then: `hq edge id` (give this id to each device), `hq edge allow <device id>`, `hq edge run`. Full guide: docs/EDGE.md. Threats and limits: docs/security/EDGE.md.";

/// The parts of HQ that `hq start`, `stop` and `restart` know. A name with a typing mistake is
/// refused before anything is stopped.
const COMPONENTS: [&str; 5] = ["all", "daemon", "relay", "discord", "telegram"];

/// Shown last in `hq --help`, so it is what a terminal still shows after the long list.
const EVERYDAY: &str = "\
Every day:
  hq                  Chat in this terminal
  hq status           The vault and what is running
  hq doctor           Look for problems and say how to fix them
  hq logs -f          Follow the log
  hq restart          Stop and start HQ
  hq update           Look for a new release
  hq backup create    Back up the vault
  hq stop-everything  Take back every permission and stop every helper

`hq <command> --help` explains one command.";

#[derive(Parser)]
#[command(name = "hq", version = commands::update::LONG_VERSION, about = "Agent-HQ: your assistant, on your own machines", after_help = EVERYDAY)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) command: Option<Commands>,

    /// Config file path override
    #[arg(long, global = true)]
    pub(crate) config: Option<String>,

    /// Vault path override
    #[arg(long, global = true)]
    pub(crate) vault: Option<String>,
}

/// What `hq space` can do besides listing.
#[derive(Subcommand, Debug)]
pub enum SpaceCommand {
    /// Answer one hook event of a coding agent (used by the agent's own settings, not typed by hand)
    Hook {
        /// session-start, prompt, pre-edit or post-edit (or an agent's native hook event name)
        event: String,
        /// Which coding agent invoked this hook: claude (default), codex or antigravity
        #[arg(long, default_value = "claude")]
        agent: String,
    },
    /// Declare the paths or globs this pane is about to change (advisory, expires in 30 minutes)
    Claim {
        /// One or more file paths, directories or globs
        #[arg(required = true)]
        paths: Vec<String>,
        /// Short note describing the work (max 80 chars)
        #[arg(long)]
        label: String,
    },
    /// Remove this pane's active claim
    Unclaim,
    /// Ask HQ who else is in this space, as this pane (an agent run by hand in a desktop terminal
    /// proves itself with the pane's own token; nothing is typed or configured)
    Status,
}

/// `hq env` subcommands.
#[derive(Subcommand)]
pub(crate) enum EnvAction {
    /// Save one provider key without the interactive walkthrough. The key is read from one line
    /// of standard input (hidden when typed at a terminal) or from `--from-env`, then the
    /// default model is tested.
    Set {
        /// openrouter, anthropic, google, cerebras, groq, deepseek or openai
        provider: String,
        /// Read the key from this environment variable instead of standard input
        #[arg(long, value_name = "VAR")]
        from_env: Option<String>,
    },
}

#[derive(Subcommand)]
pub(crate) enum Commands {
    // ─── Getting Started ─────────────────────────────────────────────
    /// Set HQ up on this machine: make the vault, find installed tools, write the config
    #[command(alias = "setup")]
    Install {
        /// Vault path override
        #[arg(long)]
        vault_path: Option<String>,
        /// Non-interactive mode (auto-detect everything, no prompts)
        #[arg(long)]
        non_interactive: bool,
        /// Upgrade system files and guides to latest version (preserves MEMORY.md, PREFERENCES.md)
        #[arg(long)]
        upgrade: bool,
        /// Minimal install: scaffold + config only, skip guides
        #[arg(long)]
        minimal: bool,
    },

    /// Walk through keys, tools and connections, step by step
    Onboard {
        /// Jump to a specific step (1-5)
        #[arg(long)]
        step: Option<u8>,
        /// Reset onboarding progress
        #[arg(long)]
        reset: bool,
        /// Read an existing coding agent's state (claude) and propose spaces, initiatives,
        /// preferences and project briefs from it
        #[arg(long, value_name = "AGENT")]
        from: Option<String>,
        /// With --from: print the proposal and write nothing
        #[arg(long)]
        dry_run: bool,
    },

    /// Manage helpers that keep running (Claude Code, Cursor, OpenCode and others)
    ///
    /// Coding agents (claude-code, cursor, opencode, antigravity, pi and others) and
    /// general-purpose agents (hermes, openclaw), which never take code work.
    Sessions {
        /// Subcommand: list (default), spawn <harness>, status <id>, logs <id>, send <id>, stop <id>, resume <id>, revoke-unsandboxed <id|all> (takes back a start with the sandbox off: stops the session, which resumes sandboxed), stats [<root id>] [--task <id>], watch (one JSON line per event) or channel (a Claude Code channel server)
        #[arg(default_value = "list")]
        sub: String,
        /// Harness name (spawn), session id (status/logs/send/stop/resume) or team root (stats)
        arg: Option<String>,
        /// Prompt text (spawn/send/resume)
        #[arg(long)]
        prompt: Option<String>,
        /// Working directory (spawn)
        #[arg(long)]
        cwd: Option<String>,
        /// Short label (spawn)
        #[arg(long)]
        label: Option<String>,
        /// host to run on, e.g. a laptop from `agent_host.hosts` (spawn; default: this machine)
        #[arg(long)]
        host: Option<String>,
        /// What the session is for (spawn): code, monitor, research, review or general.
        /// Default: code for a coding agent, general for a general-purpose agent, which refuses code.
        #[arg(long)]
        purpose: Option<String>,
        /// Session id a monitor or reviewer watches (spawn; repeatable; needs --task)
        #[arg(long)]
        observe: Vec<String>,
        /// HQ task (id or display id) the session works on (spawn)
        #[arg(long)]
        task: Option<String>,
        /// Model to start the agent on, passed with its CLI's --model flag (spawn)
        #[arg(long)]
        model: Option<String>,
        /// Work on this branch in a git worktree of its own, so it never shares a working
        /// tree with another agent (spawn)
        #[arg(long)]
        branch: Option<String>,
        /// Start a new --branch at this ref instead of the folder's current commit (spawn)
        #[arg(long)]
        from: Option<String>,
        /// A path, relative to --cwd, the session writes to; repeat for more (spawn)
        #[arg(long)]
        owns: Vec<String>,
        /// Command policy to run under: builder, reviewer, one from agent_host.command_policies,
        /// or none (spawn; default: builder for code, reviewer for review)
        #[arg(long)]
        policy: Option<String>,
        /// Log lines to tail (logs)
        #[arg(long, default_value_t = 40)]
        lines: usize,
        #[command(flatten)]
        watch: Box<commands::sessions_watch::WatchArgs>,
    },

    /// General-purpose agents that run the tasks assigned to them (config `stack:`)
    Stack {
        /// list (default) or run <specialist> <task>
        #[arg(default_value = "list")]
        sub: String,
        /// Specialist name (run)
        name: Option<String>,
        /// Task id or display id (run)
        task: Option<String>,
        /// Print JSON (list)
        #[arg(long)]
        json: bool,
    },

    /// How far HQ's checks of finished tasks can be trusted, and the audits you answer
    Verify {
        /// status (default), rollout, audits, pull [n], agree <id>, disagree <id>, holds, veto <task>, briefing [hours], queue or sweep <verb>
        #[arg(default_value = "status")]
        sub: String,
        /// A count (pull), an audit id (agree, disagree), a task (veto) or a sweep verb
        /// (plan, list, show, run, pause, resume, cancel, apply, undo)
        arg: Option<String>,
        /// A sweep id (sweep show, run, pause, resume, cancel, apply, undo)
        extra: Option<String>,
        /// Why you disagree or veto (disagree, veto)
        #[arg(long)]
        note: Option<String>,
        /// Sweep over one initiative (sweep plan)
        #[arg(long)]
        initiative: Option<String>,
        /// Sweep over tasks that entered review on or after this date, YYYY-MM-DD (sweep plan)
        #[arg(long)]
        since: Option<String>,
        /// Confirm an apply that moves more than the configured threshold (sweep apply)
        #[arg(long)]
        confirm: bool,
        /// Print JSON (status, audits, holds, sweep list, sweep show)
        #[arg(long)]
        json: bool,
    },

    /// Run a private WireGuard network between your devices
    Net {
        #[command(subcommand)]
        action: NetAction,
        /// Where hq keeps the plane's settings and peers (default: ~/.hq/net)
        #[arg(long, global = true, hide = true)]
        dir: Option<PathBuf>,
        /// The directory the root applier reads its input from (default: /var/lib/hq-net)
        #[arg(long, global = true, hide = true)]
        spool: Option<PathBuf>,
    },

    /// Run the public forwarder that reaches your devices without reading their traffic
    #[command(long_about = EDGE_HELP)]
    Edge {
        #[command(subcommand)]
        action: EdgeAction,
    },

    /// Join this computer to the HQ on your phone, with the link the phone shows
    #[cfg(all(unix, feature = "bridge"))]
    Join {
        /// The phone's link (hqpair://...), from Pair a device, Add a computer. Asked for when left out
        link: Option<String>,
        #[command(flatten)]
        net: commands::bridge::NetArgs,
    },

    /// Pair your machines with a QR code: pair, join, ping, peers, revoke
    #[cfg(all(unix, feature = "bridge"))]
    #[command(subcommand)]
    Bridge(commands::bridge::BridgeAction),

    /// Open HQ's web app on your phone from anywhere: status, on, code, off
    #[cfg(all(unix, feature = "bridge"))]
    Phone(commands::phone::PhoneArgs),

    /// Give model access to someone you trust, or receive it, with a one-time code
    #[cfg(all(unix, feature = "bridge"))]
    #[command(subcommand)]
    Provision(commands::provision::ProvisionAction),

    /// Add HQ to Claude Code and Claude Desktop through the paired machine
    #[cfg(all(unix, feature = "bridge"))]
    #[command(subcommand)]
    Claude(commands::claude::ClaudeAction),

    /// Run or look into the host that holds terminals and coding agents
    Host {
        /// serve (run the host in this terminal), status, stop, reload (move to the hq now installed, with terminals still running), lockdown [reason] (stop every agent and refuse new ones), unlock (lift a lockdown; only on this machine), screen-password [forget] (keep the password HQ types to unlock this Mac; only on this machine), windows-screen [test|off] (on a Windows PC running the host in WSL2: let the program hq-screen on the Windows side show and control the desktop; test looks at the screen once to show it works), phone-pin [forget] (on a host running on an Android phone, keep the PIN HQ types to unlock it; only on that phone), install (run it as a login service), sign <path> (macOS: give an hq binary the stable local signature when this machine has one), join (print this machine's join code), add <code> (pair a machine, on the HQ side), check <host>, authorize (pin a remote key to the gate; with --gate-key, a server's key for the TCP gate), gate-key <host> (make this server's key for a host's TCP gate), report (used by agent hooks), or gate (the ssh forced command for remote access)
        #[arg(default_value = "status")]
        sub: String,
        /// add: the join code; check: the host name; join: the name for this machine; lockdown: the reason; sign: the binary to sign
        arg: Option<String>,
        /// Directory holding host.sock and operator.token (default: ~/.hq/run/host)
        #[arg(long)]
        dir: Option<std::path::PathBuf>,
        /// serve only: also start agents that are not under the process sandbox. Without it the host refuses them, whoever asks.
        #[arg(long)]
        allow_unsandboxed: bool,
        /// serve only: most agents running or waiting at once (default 64)
        #[arg(long)]
        max_agents: Option<usize>,
        /// serve only: most agents started within 10 minutes before the host locks itself (default 50)
        #[arg(long)]
        max_starts: Option<usize>,
        /// authorize only: the ssh public key to pin to `hq host gate`
        #[arg(long)]
        key: Option<String>,
        /// authorize only: a server's gate public key (from `hq host gate-key`) for the TCP gate
        #[arg(long)]
        gate_key: Option<String>,
        /// authorize only: the address the key may connect from (ssh `from=`, or the TCP gate's `from=`)
        #[arg(long)]
        from: Option<String>,
        /// relay and sandbox-init (run inside a Linux sandbox): the loopback port to serve
        #[arg(long)]
        port: Option<u16>,
        /// relay and sandbox-init: the unix socket the relay forwards to
        #[arg(long)]
        unix: Option<std::path::PathBuf>,
        /// sandbox-init: the agent command to run after `--`
        #[arg(last = true)]
        rest: Vec<String>,
        /// join: this machine's tailnet address when tailscale cannot be asked
        #[arg(long)]
        addr: Option<String>,
    },

    /// Internal: detached applier spawned by self_update_install
    #[command(name = "self-apply", hide = true)]
    SelfApply {
        /// Self-update run id to apply
        #[arg(long)]
        run_id: i64,
    },

    /// Internal: the Ekyuma browser-engine worker (JSON lines on stdin and stdout), started by a host
    #[command(name = "e2e-worker", hide = true)]
    E2eWorker {
        /// `--max-cpu-secs N`, `--max-memory-mb N` (Linux only) or `--version`
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// Internal: pre/post-restart broadcast, called by the deploy tooling
    #[command(name = "notify-restart", hide = true)]
    NotifyRestart {
        /// pre | post-ok | post-rolled-back
        phase: String,
        #[arg(long, default_value = "deploy")]
        reason: String,
        #[arg(long)]
        sha: Option<String>,
    },

    /// Look for, install or roll back a signed release
    Update(commands::update::UpdateArgs),

    /// Internal: vault DB snapshot/restore/count, run as the service user by `hq update`
    #[command(name = "update-db", hide = true)]
    UpdateDb {
        /// snapshot <src> <dest> | restore <db> <snapshot> | count <db>
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// The same as `hq doctor`
    Health,

    /// Print a one-time code that makes a Telegram or Discord chat yours
    Pair {
        /// Relay to pair: telegram or discord
        #[arg(long, default_value = "telegram")]
        platform: String,
    },

    /// Look for problems and say how to fix them
    Doctor {
        /// List every outbound destination this config can reach, and (under `profile: lite`)
        /// exit non-zero if any is not allowed
        #[arg(long)]
        egress: bool,
        /// Read-only checks for a managed Windows computer (notes in a synced folder, tools, port)
        #[arg(long)]
        windows: bool,
    },

    /// Start the web app when you sign in (Windows, per user): on, off, status
    Autostart {
        #[arg(default_value = "status")]
        sub: String,
    },

    /// Move notes between HQ Lite and Full HQ: export <folder> | import <folder>
    Lite {
        sub: String,
        folder: Option<std::path::PathBuf>,
    },

    /// Back up the vault, encrypted: create, verify, restore, keygen, prune
    Backup {
        #[command(subcommand)]
        command: BackupCommand,
    },

    /// Restore an encrypted backup into a new or empty folder (the same as `hq backup restore`)
    Restore(RestoreArgs),

    /// Personal finance from mobile-money messages, on this machine only
    Finance {
        #[command(subcommand)]
        command: commands::finance::FinanceCommand,
    },

    /// Documents and storage: measure, shrink, undo
    Suite {
        #[command(subcommand)]
        command: commands::suite::SuiteCommand,
    },

    /// Set up API keys interactively, or set one with `hq env set <provider>`
    Env {
        #[command(subcommand)]
        action: Option<EnvAction>,
    },

    /// Tasks from a terminal (the same scope as the tasks-only MCP key), and task time reports
    #[command(alias = "tasks")]
    Task {
        #[command(subcommand)]
        cmd: commands::task::TaskCmd,
    },

    /// Answer with your ChatGPT plan (Sign in with ChatGPT)
    Chatgpt {
        #[command(subcommand)]
        cmd: commands::chatgpt::ChatgptCmd,
    },

    /// Connect a GitHub Copilot seat (personal or organization)
    Copilot {
        /// Subcommand: signin (connect with a short code), signout, status, link (use the seat
        /// `gh` is signed in to), or init (write HQ's terminal instructions for coding agents)
        #[arg(default_value = "link")]
        sub: String,
        /// Use this model instead of the preference list
        #[arg(long)]
        model: Option<String>,
        /// Write the backend into the config file instead of printing it
        #[arg(long)]
        write: bool,
        /// With `init`: write AGENTS.md instead of .github/copilot-instructions.md
        #[arg(long)]
        agents: bool,
        /// With `signin`: the GitHub Enterprise Cloud address (name.ghe.com) of an organization
        /// that keeps its accounts there. Leave out for github.com.
        #[arg(long)]
        host: Option<String>,
    },

    // ─── Chat & Agents ───────────────────────────────────────────────
    /// Chat in this terminal (what plain `hq` does)
    Chat {
        /// Model to use (e.g., anthropic/claude-sonnet-4)
        #[arg(short, long)]
        model: Option<String>,
        /// Launch fullscreen TUI mode
        #[arg(long)]
        tui: bool,
        /// Named permission preset bundling security profile + permission
        /// mode: read-only, workspace-write, or danger-full-access.
        #[arg(long)]
        permission_preset: Option<String>,
        /// Use a running daemon's backend instead of building one in-process.
        /// Bare `--server` means the configured loopback daemon; a URL targets
        /// another one (non-loopback needs https and HQ_WEB_AUTH_TOKEN).
        /// Without this flag chat runs in-process; HQ_CHAT_SERVER=auto opts
        /// into using a loopback daemon when one answers.
        #[arg(long, value_name = "URL", num_args = 0..=1, default_missing_value = "")]
        server: Option<String>,
        /// Always run in-process (the default), even with HQ_CHAT_SERVER=auto.
        #[arg(long, conflicts_with = "server")]
        local: bool,
        /// Run one turn with this prompt, print the reply, and exit.
        #[arg(short, long)]
        prompt: Option<String>,
    },

    // ─── Services ────────────────────────────────────────────────────
    /// Show the vault and what is running
    #[command(alias = "s")]
    Status,

    /// Start HQ components
    Start {
        /// Which part
        #[arg(default_value = "all", value_parser = COMPONENTS)]
        component: String,
    },

    /// Stop HQ components
    Stop {
        /// Which part
        #[arg(default_value = "all", value_parser = COMPONENTS)]
        component: String,
    },

    /// Restart HQ components (stop + start)
    #[command(alias = "r")]
    Restart {
        /// Which part
        #[arg(default_value = "all", value_parser = COMPONENTS)]
        component: String,
    },

    // ─── Monitoring ──────────────────────────────────────────────────
    /// View recent log lines (journald under systemd, log files otherwise)
    #[command(alias = "l")]
    Logs {
        /// Which log: daemon (with the chat relays), host, bridge, web, all
        #[arg(default_value = "daemon")]
        target: String,
        /// Number of lines
        #[arg(short = 'n', long, short_alias = 'l', default_value = "30")]
        lines: usize,
        /// Keep streaming new lines
        #[arg(short, long)]
        follow: bool,
        /// Only error lines
        #[arg(long)]
        errors: bool,
    },

    /// Deprecated: `hq logs --errors`
    #[command(alias = "e", hide = true)]
    Errors {
        #[arg(default_value = "daemon")]
        target: String,
        #[arg(short, long, default_value = "20")]
        lines: usize,
    },

    /// Deprecated: `hq logs -f`
    #[command(alias = "f", hide = true)]
    Follow {
        #[arg(default_value = "daemon")]
        target: String,
    },

    /// Show every process HQ runs
    #[command(alias = "p")]
    Ps,

    /// Who else is working in this space of the desktop app, and on what
    Space {
        /// Print the note as JSON instead of text
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        command: Option<SpaceCommand>,
    },

    // ─── Vault Operations ────────────────────────────────────────────
    /// Vault operations (list, read, write, export, export-pdf, inventory, import, score, stats, context)
    Vault {
        /// Subcommand: list, tree, read, write, export, export-pdf, inventory, import, stats, context
        #[arg(default_value = "stats")]
        sub: String,
        /// Additional arguments (options such as `-o` pass through to the subcommand)
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// Search vault notes
    Search {
        /// Search query
        query: Vec<String>,
        /// Max results
        #[arg(short, long, default_value = "20")]
        limit: usize,
        /// Print one JSON object instead of text
        #[arg(long)]
        json: bool,
    },

    /// Build the search index again from the notes
    Reindex,

    /// Show/manage memory and system context
    Memory {
        /// Subcommand: show, facts, add, soul, preferences, context
        #[arg(default_value = "show")]
        sub: String,
        /// Additional arguments
        args: Vec<String>,
    },

    /// Make writing-quality profiles
    Profile(commands::profile::ProfileArgs),

    // ─── Agents ──────────────────────────────────────────────────────
    /// Inspect and maintain the vault mailboxes (relay and agent-worker)
    Mailbox {
        /// Subcommand: list (default), archive
        #[arg(default_value = "list")]
        sub: String,
        /// Additional arguments: --older-than-days N, --dry-run
        #[arg(allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// List agent definitions, or show one
    Agents {
        /// Subcommand: list, show
        #[arg(default_value = "list")]
        sub: String,
        /// Additional arguments
        args: Vec<String>,
    },

    // ─── Configuration ───────────────────────────────────────────────
    /// Show/edit configuration
    Config {
        /// Config key to show or set
        key: Option<String>,
        /// Value to set
        value: Option<String>,
    },

    /// Give other AI apps HQ's tools: install, status, remove, doctor
    Mcp {
        /// Subcommand: status, install, remove, doctor. Only install and remove change files
        #[arg(default_value = "status")]
        sub: String,
        /// Project directory for the project-level configs (default: current directory)
        path: Option<String>,
        /// Only this client: claude-desktop, claude-code, vscode, cursor, antigravity, copilot, opencode, project
        #[arg(long)]
        target: Option<String>,
        /// Only the per-user configs, skip the project files
        #[arg(long)]
        global: bool,
        /// What the installed stdio server may reach: full or tasks. Needs --target. Unset keeps
        /// the scope an existing entry has (full for a new one)
        #[arg(long, value_enum)]
        scope: Option<commands::cursor_mcp_config::ServeScope>,
        /// Point VS Code at a remote HQ's /mcp URL instead (the key is asked for, never written)
        #[arg(long)]
        url: Option<String>,
    },

    /// Start the MCP stdio server (used by Claude Desktop / editors)
    #[command(name = "mcp-serve", hide = true)]
    McpServe {
        /// Limit the server to a scope's tools: full (default) or tasks
        #[arg(long, value_enum, default_value = "full")]
        scope: commands::cursor_mcp_config::ServeScope,
        /// Relay to the `remote_mcp` entry with this name instead of serving this machine's
        /// vault (for a client that starts only stdio servers, such as Claude Desktop)
        #[arg(long, conflicts_with = "scope")]
        remote: Option<String>,
    },

    // ─── Background Daemon ───────────────────────────────────────────
    /// Daemon management (stop/status/logs)
    #[command(alias = "d")]
    Daemon {
        /// Subcommand: stop, status, logs
        #[arg(default_value = "status")]
        sub: String,
        /// Optional argument (e.g., number of log lines)
        arg: Option<String>,
    },

    // ─── Advanced ────────────────────────────────────────────────────
    /// End every HQ process at once, without a clean stop
    #[command(alias = "k")]
    Kill,

    /// Remove stale locks and orphans
    #[command(alias = "c")]
    Clean,

    /// Saved logins for HQ's browser tool (`hq browser login add|list|remove`)
    #[command(subcommand)]
    Browser(commands::browser_login::BrowserAction),

    /// Your keys for online tools, sealed on this computer (`hq lockbox add|list|uses|remove`)
    #[command(subcommand)]
    Lockbox(commands::lockbox::LockboxAction),

    /// Send text to your other devices: `hq send "..."`, pipe it in, or bare to send what you copied
    Send {
        /// The text; else what is piped in, else this computer's clipboard
        words: Vec<String>,
        /// A password, key or code: covered on screen and removed after 10 minutes
        #[arg(long)]
        secret: bool,
    },

    /// Set up the Agent HQ Chrome extension
    Chrome {
        /// Subcommand: install, profiles, status, pair, unpair
        #[arg(default_value = "install")]
        sub: String,
        /// Chrome's NativeMessagingHosts folder (default: the per-user one for this system)
        #[arg(long)]
        hosts_dir: Option<std::path::PathBuf>,
        /// status: print it as JSON
        #[arg(long)]
        json: bool,
    },

    /// Run HQ in the background from sign-in (launchd or systemd)
    Service {
        /// Subcommand: install, uninstall, status
        #[arg(default_value = "status")]
        sub: String,
        /// Target: all, agent, relay, daemon, or lite (HQ Lite: stop the server, remove autostart)
        #[arg(default_value = "all")]
        target: String,
    },

    /// Stop running in the background (same as `hq service uninstall`)
    Uninstall {
        /// Target: all, agent, relay, daemon
        #[arg(default_value = "all")]
        target: String,
    },

    // ─── Tools & Diagrams ────────────────────────────────────────────
    /// Check/install CLI tools
    #[command(alias = "t")]
    Tools,

    /// Manage local models (status, setup, recommend)
    Models {
        /// Subcommand: status, setup, recommend
        #[arg(default_value = "status")]
        sub: String,
    },

    // ─── Lane quotas ─────────────────────────────────────────────────
    /// Show what is left of each coding-agent lane's allowance, per host
    Quota {
        /// Print the readings as JSON
        #[arg(long)]
        json: bool,
        /// Ask the hosts now instead of using a recent stored reading
        #[arg(long)]
        refresh: bool,
        /// Only this lane (claude, codex, copilot, agy, cursor, or a profile name)
        #[arg(long)]
        lane: Option<String>,
        /// Only this host (see `hq host list`)
        #[arg(long)]
        host: Option<String>,
    },

    // ─── Sandbox grants ──────────────────────────────────────────────
    /// List or revoke the sandbox access helpers asked HQ for
    Grants {
        /// Subcommand: list, revoke, profile
        #[arg(default_value = "list")]
        sub: String,
        /// For revoke: a grant id, or a session id to revoke all of its grants. For profile: the
        /// session id (or, with --task, the task id) to bind
        target: Option<String>,
        /// For profile: the access profile's name from agent_host.grants.profiles, or `none`
        name: Option<String>,
        /// For profile: `target` is a task id, so every session on it gets the profile
        #[arg(long)]
        task: bool,
        /// Print the grants as JSON
        #[arg(long)]
        json: bool,
    },

    /// Take back every permission HQ has and stop every helper, now
    ///
    /// Every computer permission and standing rule, every waiting request (declined), every
    /// approval to run without a sandbox, and every running helper. Nothing is kept. Only you can
    /// run it: no tool a model can call does.
    StopEverything,

    // ─── Usage ───────────────────────────────────────────────────────
    /// Show LLM cost and tokens from recorded calls
    Usage {
        /// Subcommand: summary, daily
        #[arg(default_value = "summary")]
        sub: String,
    },

    /// Show what left this machine
    ///
    /// Model calls per provider, notes sent to each, and what the folder rules (`egress.rules`)
    /// held back.
    Egress {
        /// How far back: 24h, 7d or a time (default 7d)
        #[arg(long)]
        since: Option<String>,
        /// List the notes under this folder
        #[arg(long)]
        folder: Option<String>,
        /// Print the report as JSON
        #[arg(long)]
        json: bool,
    },

    // ─── Web Dashboard ───────────────────────────────────────────────
    /// Start the web app and open it in the browser
    #[command(alias = "pwa", alias = "dashboard")]
    Web(commands::web::WebArgs),

    // ─── Developer Workflow ───────────────────────────────────────
    /// Show LLM cost and tokens by model (same as `hq usage summary`)
    Cost,

    /// Show LLM cost and tokens by day and model (same as `hq usage daily`)
    Summary,

    /// Shortcut tool management and smoke tests
    Shortcuts {
        /// Subcommand: list, test
        #[arg(default_value = "list")]
        sub: String,
    },

    /// Manage vault skills
    #[command(alias = "skill", subcommand)]
    Skills(SkillsAction),

    /// List or clear the notifications waiting to go out
    #[command(alias = "q", subcommand)]
    Queue(QueueAction),

    /// The claude.ai connector: status, allow a new connection, revoke clients
    #[command(subcommand)]
    Connector(ConnectorAction),

    /// Outside agents with a key of their own: add, list, pause, revoke
    #[command(subcommand)]
    Principal(PrincipalAction),

    /// Connect your own GitHub App so HQ can work on your repositories
    #[command(subcommand)]
    Github(commands::github::GithubAction),

    /// Show what HQ's quick yes-or-no checks decided, and what they cost
    Decisions {
        /// How many days back to summarize
        #[arg(long, default_value = "7")]
        days: u32,
        /// Only this gate, e.g. memory_turn
        #[arg(long)]
        site: Option<String>,
    },

    /// How the small on-device models compare with the calls they watch
    #[command(subcommand)]
    Tiny(commands::tiny::TinyAction),

    /// Questions with a recommended default and a deadline: create, list, answer
    #[command(subcommand)]
    Decide(commands::decide::DecideAction),
    /// Set, list and finish reminders HQ rings on your phone
    #[command(subcommand)]
    Reminders(commands::reminders::RemindersAction),

    /// The few lanes of work you chose to move forward: list, add, park, remove
    #[command(subcommand)]
    Focus(commands::focus::FocusAction),

    /// Tidy the inbox
    ///
    /// `hq inbox tidy` counts (and with --apply moves) stale helper requests, `hq inbox restore`
    /// brings them back.
    #[command(subcommand)]
    Inbox(commands::inbox::InboxAction),

    /// Domains HQ may fetch without asking you
    #[command(subcommand)]
    Trust(commands::trust::TrustAction),

    /// Rules HQ learned from your approvals: list or remove
    #[command(subcommand)]
    Rules(commands::rules::RulesAction),

    /// Write `HQ/Scorecard.md`: counts that say whether HQ is getting better
    Scorecard {
        /// Print the numbers instead of writing the note
        #[arg(long)]
        print: bool,
    },

    /// How HQ is used on this machine (counts only)
    Adoption {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Count tool and model use on this machine (never arguments, messages or paths)
    Audit {
        /// How many days back to read (default 30)
        #[arg(long)]
        days: Option<i64>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },

    /// Look into past approvals: `hq approvals census`, `hq approvals stats`
    #[command(subcommand)]
    Approvals(commands::approvals::ApprovalsAction),

    /// Your machines: list, look, set roles, forget
    #[command(subcommand)]
    Machines(commands::machines::MachinesAction),

    /// The app lock PIN: `hq lock status`, or `hq lock clear` for a forgotten PIN
    #[command(subcommand)]
    Lock(commands::lock::LockAction),

    /// The "I can also do this for you" offers: `hq offers replay` tunes them on past chats
    #[command(subcommand)]
    Offers(OffersAction),

    /// Show version and build info
    Version,
}
