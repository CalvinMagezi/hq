//! Local record of every owner approval decision (Workstream W2 of
//! `docs/plans/unattended-work.md`, migration `205_approval_decisions.sql`).
//!
//! Written only from the owner's answer paths and on expiry inside `value_items`. No model or
//! tool writes or reads it, and nothing here sends data off the device
//! (`docs/security/ADOPTION_DATA.md`).
//!
//! Privacy invariant: only the tool name, a stripped command shape (program plus leading
//! subcommand words only; never argument values, paths, flag values or message text), a closed
//! folder class, the taint source tool name if any, the verdict, how it settled, and seconds
//! waited are stored.

use anyhow::Result;
use chrono::{DateTime, NaiveDateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::Value;

use crate::Database;

/// Maximum characters stored for a taint source name.
const MAX_TAINT_SOURCE_CHARS: usize = 64;

/// How an owner approval request settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Approved,
    Declined,
    Expired,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::Declined => "declined",
            Self::Expired => "expired",
        }
    }

    pub fn from_stored(s: &str) -> Option<Self> {
        match s {
            "approved" => Some(Self::Approved),
            "declined" => Some(Self::Declined),
            "expired" => Some(Self::Expired),
            _ => None,
        }
    }
}

/// Coarse class of the folder a request touches, never the path itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderClass {
    /// Inside one of the usual project roots under a home directory.
    WorkFolder,
    /// Temporary / scratch directories (`/tmp`, `/private/tmp`, `/var/tmp`).
    Scratch,
    /// System directories (`/etc`, `/usr`, `/System`, `/Library`, `/`, etc.).
    System,
    /// Dot-folders under home (`~/.ssh`, `~/.hq`, `~/.config`, ...) or `~/Library`.
    SensitiveHome,
    /// Other locations under a home directory (`Downloads`, `Desktop`, home root, etc.).
    HomeOther,
    /// Any other path (relative or non-standard absolute path).
    Other,
    /// The call names no folder or file path.
    None,
}

impl FolderClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WorkFolder => "work_folder",
            Self::Scratch => "scratch",
            Self::System => "system",
            Self::SensitiveHome => "sensitive_home",
            Self::HomeOther => "home_other",
            Self::Other => "other",
            Self::None => "none",
        }
    }

    pub fn from_stored(s: &str) -> Self {
        match s {
            "work_folder" => Self::WorkFolder,
            "scratch" => Self::Scratch,
            "system" => Self::System,
            "sensitive_home" => Self::SensitiveHome,
            "home_other" => Self::HomeOther,
            "other" => Self::Other,
            _ => Self::None,
        }
    }
}

/// One recorded decision row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DecisionRow {
    pub item_id: String,
    pub tool: String,
    pub shape: String,
    pub folder_class: FolderClass,
    pub taint_source: Option<String>,
    pub verdict: Verdict,
    pub how: String,
    pub seconds_waited: i64,
    pub asked_at: String,
    pub decided_at: String,
}

/// Aggregated waiting time and verdict counts for one `(tool, shape)` pair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShapeStats {
    pub tool: String,
    pub shape: String,
    pub total: usize,
    pub approved: usize,
    pub declined: usize,
    pub expired: usize,
    pub total_wait_secs: i64,
}

impl ShapeStats {
    /// Human-readable label: `<tool>: <shape>` when a shape is present, else `<tool>`.
    pub fn label(&self) -> String {
        if self.shape.is_empty() {
            self.tool.clone()
        } else {
            format!("{}: {}", self.tool, self.shape)
        }
    }
}

/// Summary report returned to `hq approvals stats`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatsReport {
    pub days: i64,
    pub total_decisions: usize,
    pub total_wait_secs: i64,
    pub shapes: Vec<ShapeStats>,
}

// ---------------------------------------------------------------------------
// Command shape extraction (NEVER stores argument values, paths, flag values,
// secrets, or message text).
// ---------------------------------------------------------------------------

/// Standard system binary directories whose basename is a public program name.
const STANDARD_BIN_PREFIXES: &[&str] = &[
    "/bin/",
    "/usr/bin/",
    "/usr/local/bin/",
    "/opt/homebrew/bin/",
    "/sbin/",
    "/usr/sbin/",
];

/// Programs that take 1 leading subcommand word (`<prog> <subcmd>`).
const ONE_SUBCMD_PROGRAMS: &[&str] = &[
    "git",
    "cargo",
    "rustup",
    "npm",
    "pnpm",
    "yarn",
    "bun",
    "go",
    "pip",
    "pip3",
    "uv",
    "poetry",
    "conda",
    "brew",
    "apt",
    "apt-get",
    "dnf",
    "yum",
    "pacman",
    "apk",
    "systemctl",
    "launchctl",
    "service",
    "kubectl",
    "helm",
    "terraform",
    "tofu",
    "pulumi",
    "fly",
    "flyctl",
    "vercel",
    "netlify",
    "railway",
    "heroku",
    "wrangler",
    "supabase",
    "firebase",
    "hq",
    "tailscale",
    "tmux",
    "screen",
    "podman",
    "docker",
    "swift",
    "dotnet",
    "gradle",
    "mvn",
    "mix",
    "bundle",
    "gem",
    "composer",
    "deno",
    "mise",
    "asdf",
    "nix",
];

/// Programs structured as `<prog> <group> <verb>` (up to 2 leading subcommand words).
const TWO_SUBCMD_PROGRAMS: &[&str] = &["gh", "glab", "aws", "gcloud", "az"];

/// `gws <service> <resource ...> <verb>` needs every word to keep the verb.
const GWS_SUBCMDS: usize = 5;

/// `git` subcommands that themselves take a nested subcommand word (`git remote add`, `git stash pop`).
const GIT_NESTED_GROUPS: &[&str] = &[
    "remote",
    "stash",
    "worktree",
    "submodule",
    "config",
    "notes",
    "lfs",
    "bisect",
    "reflog",
];

/// `docker` / `podman` subcommands that take a nested subcommand word (`docker compose up`).
const DOCKER_NESTED_GROUPS: &[&str] = &[
    "compose",
    "buildx",
    "container",
    "image",
    "volume",
    "network",
    "system",
    "context",
    "manifest",
    "plugin",
    "swarm",
    "stack",
    "service",
    "secret",
    "config",
    "node",
];

/// Common secret token prefixes that must never be stored even if passed as a program token.
const SECRET_PREFIXES: &[&str] = &[
    "sk-", "pk-", "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "akia", "asia", "xoxb-", "xoxp-", "eyj",
    "bearer", "token", "secret",
];

/// Computes the privacy-safe shape for an owner approval call.
///
/// For command tools (`host_run`, `bash`, `google_workspace`), extracts only the program name
/// and leading subcommand words. For action-based tools, extracts a plain ASCII action word
/// when present. Never stores argument values, paths, flag values, secrets, or message text.
pub fn shape_of(tool: &str, args: &Value) -> String {
    match tool {
        "host_run" => {
            if let Some(arr) = args.get("argv").and_then(Value::as_array) {
                let words: Vec<&str> = arr.iter().filter_map(Value::as_str).collect();
                return command_shape_from_argv(&words);
            }
            String::new()
        }
        "bash" => args
            .get("command")
            .and_then(Value::as_str)
            .map(command_shape_from_shell)
            .unwrap_or_default(),
        "google_workspace" => {
            // `google_workspace` passes a `gws` subcommand string in `command` (e.g. `gmail send ...`).
            let Some(cmd) = args.get("command").and_then(Value::as_str) else {
                return String::new();
            };
            let tokens = tokenize_first_command(cmd);
            let refs: Vec<&str> = tokens.iter().map(String::as_str).collect();
            let mut full = Vec::with_capacity(refs.len() + 1);
            full.push("gws");
            full.extend(refs);
            let shape = command_shape_from_argv(&full);
            shape
                .strip_prefix("gws ")
                .unwrap_or(if shape == "gws" { "" } else { &shape })
                .to_string()
        }
        _ => {
            // For structured tools with a plain `action` (e.g. `office_file`, `config_edit`,
            // `pr_merge`) or `<server>_call` with a plain `tool` name, keep only a safe identifier.
            if let Some(action) = args.get("action").and_then(Value::as_str)
                && is_subcommand_word(action)
            {
                return action.to_string();
            }
            if tool.ends_with("_call")
                && let Some(inner) = args.get("tool").and_then(Value::as_str)
                && is_subcommand_word(inner)
            {
                return inner.to_string();
            }
            String::new()
        }
    }
}

/// Extracts the command shape from a shell command string (e.g. `bash` tool's `command`).
pub fn command_shape_from_shell(command: &str) -> String {
    let trimmed = strip_leading_cd(command);
    let tokens = tokenize_first_command(trimmed);
    let refs: Vec<&str> = tokens.iter().map(String::as_str).collect();
    command_shape_from_argv(&refs)
}

/// Extracts the command shape from an `argv` slice (e.g. `host_run`'s `argv`).
pub fn command_shape_from_argv(argv: &[&str]) -> String {
    let mut i = 0;
    // Skip leading KEY=VAL environment assignments.
    while i < argv.len() && is_env_assignment(argv[i]) {
        i += 1;
    }
    // Skip `env` wrapper and its flags/assignments.
    if i < argv.len() && normalize_program(argv[i]) == "env" {
        i += 1;
        while i < argv.len() {
            let tok = argv[i];
            if tok == "--" {
                i += 1;
                break;
            }
            if matches!(tok, "-u" | "-C" | "-S" | "--unset" | "--chdir") {
                i += 2;
                continue;
            }
            if tok.starts_with('-') || is_env_assignment(tok) {
                i += 1;
                continue;
            }
            break;
        }
    }
    if i >= argv.len() {
        return String::new();
    }

    let prog = normalize_program(argv[i]);
    if prog.is_empty() {
        return String::new();
    }
    i += 1;

    // `sudo` keeps its prefix and includes the wrapped command's shape.
    if prog == "sudo" {
        while i < argv.len() {
            let tok = argv[i];
            if tok == "--" {
                i += 1;
                break;
            }
            if matches!(
                tok,
                "-u" | "-g" | "-C" | "-D" | "-h" | "-p" | "-r" | "-t" | "-U"
            ) {
                i += 2;
                continue;
            }
            if tok.starts_with('-') || is_env_assignment(tok) {
                i += 1;
                continue;
            }
            break;
        }
        let inner = command_shape_from_argv(&argv[i..]);
        return if inner.is_empty() {
            "sudo".to_string()
        } else {
            format!("sudo {inner}")
        };
    }

    if prog == "gws" {
        let words = argv[i..].iter().take_while(|w| is_subcommand_word(w));
        let mut out = vec![prog.as_str()];
        out.extend(words.take(GWS_SUBCMDS).copied());
        return out.join(" ");
    }

    let max_subcmds = if TWO_SUBCMD_PROGRAMS.contains(&prog.as_str()) {
        2
    } else if ONE_SUBCMD_PROGRAMS.contains(&prog.as_str()) {
        1
    } else {
        0
    };

    if max_subcmds == 0 {
        return prog;
    }

    // For `git`, skip leading global options like `-C <dir>`, `-c k=v`, `--git-dir <dir>`
    // so `git -C /secret/path push origin main` becomes `git push` without storing the path.
    if prog == "git" {
        while i < argv.len() {
            let tok = argv[i];
            if matches!(
                tok,
                "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env"
            ) {
                i += 2;
                continue;
            }
            if tok.starts_with('-') {
                i += 1;
                continue;
            }
            break;
        }
    }

    let mut out = vec![prog.clone()];
    if i < argv.len() && is_subcommand_word(argv[i]) {
        let first_sub = argv[i];
        out.push(first_sub.to_string());
        i += 1;

        let wants_second = max_subcmds >= 2
            || (prog == "git" && GIT_NESTED_GROUPS.contains(&first_sub))
            || (matches!(prog.as_str(), "docker" | "podman")
                && DOCKER_NESTED_GROUPS.contains(&first_sub));

        if wants_second && i < argv.len() && is_subcommand_word(argv[i]) {
            out.push(argv[i].to_string());
        }
    }

    out.join(" ")
}

/// Strips a leading `cd <dir> &&` or `cd <dir>;` prefix so `cd /secret/repo && git push`
/// records `git push` and never leaks `/secret/repo`.
fn strip_leading_cd(command: &str) -> &str {
    let trimmed = command.trim_start();
    let Some(rest) = trimmed.strip_prefix("cd") else {
        return trimmed;
    };
    let Some(rest) = rest.strip_prefix(char::is_whitespace) else {
        return trimmed;
    };
    let rest = rest.trim_start();
    let after = match rest.chars().next() {
        Some(q @ ('"' | '\'')) => {
            let body = &rest[1..];
            let Some(end) = body.find(q) else {
                return trimmed;
            };
            &body[end + 1..]
        }
        Some(_) => {
            let end = rest
                .find(|c: char| c.is_whitespace() || c == ';' || c == '&')
                .unwrap_or(rest.len());
            &rest[end..]
        }
        None => return trimmed,
    };
    let after = after.trim_start();
    if let Some(next) = after.strip_prefix("&&") {
        next.trim_start()
    } else if let Some(next) = after.strip_prefix(';') {
        next.trim_start()
    } else {
        trimmed
    }
}

/// Splits the first simple command in a shell line into tokens, stopping at shell control
/// operators (`&&`, `||`, `;`, `|`, `&`, `>`, `<`, newline, backtick, `$(`).
fn tokenize_first_command(s: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    let mut quote: Option<char> = None;

    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                } else {
                    cur.push(c);
                }
            }
            None => match c {
                '\'' | '"' => quote = Some(c),
                '\\' => {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                }
                c if c.is_whitespace() => {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                    if c == '\n' {
                        break;
                    }
                }
                ';' | '|' | '&' | '>' | '<' | '`' => {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                    break;
                }
                '$' if chars.peek() == Some(&'(') => {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                    break;
                }
                _ => cur.push(c),
            },
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn is_env_assignment(tok: &str) -> bool {
    let Some((name, _)) = tok.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !name.as_bytes()[0].is_ascii_digit()
}

/// Normalizes a program token so no user path or secret ever leaks.
fn normalize_program(raw: &str) -> String {
    let tok = raw.trim();
    if tok.is_empty() {
        return String::new();
    }
    if tok.contains('/') {
        // Only standard system bin paths yield their basename; any other path becomes `<path>`.
        for prefix in STANDARD_BIN_PREFIXES {
            if let Some(rest) = tok.strip_prefix(prefix)
                && !rest.contains('/')
                && is_plain_program(rest)
            {
                return rest.to_ascii_lowercase();
            }
        }
        return "<path>".to_string();
    }
    if is_plain_program(tok) {
        tok.to_ascii_lowercase()
    } else {
        "<cmd>".to_string()
    }
}

fn is_plain_program(tok: &str) -> bool {
    if tok.is_empty() || tok.len() > 32 || tok.starts_with('-') || tok.starts_with('.') {
        return false;
    }
    let lower = tok.to_ascii_lowercase();
    if SECRET_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return false;
    }
    tok.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'))
}

/// A subcommand word: plain lowercase ASCII identifier, never a flag, path, number, URL, or secret.
fn is_subcommand_word(tok: &str) -> bool {
    if tok.is_empty() || tok.len() > 24 {
        return false;
    }
    let bytes = tok.as_bytes();
    if !bytes[0].is_ascii_lowercase() {
        return false;
    }
    if SECRET_PREFIXES.iter().any(|p| tok.starts_with(p)) {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-' || *b == b'_')
}

// ---------------------------------------------------------------------------
// Folder classification (NEVER stores the path itself).
// ---------------------------------------------------------------------------

/// Usual project roots under a home directory (mirrors `hq_tools::host_run::work_folder`).
const USUAL_WORK_ROOTS: &[&str] = &[
    "Documents/GitHub",
    "Documents/Projects",
    "Documents/Code",
    "GitHub",
    "Developer",
    "Projects",
    "projects",
    "code",
    "Code",
    "src",
    "dev",
    "repos",
    "workspace",
    "git",
];

const SYSTEM_TOP_DIRS: &[&str] = &[
    "etc",
    "usr",
    "bin",
    "sbin",
    "lib",
    "lib32",
    "lib64",
    "boot",
    "dev",
    "proc",
    "sys",
    "var",
    "run",
    "opt",
    "root",
    "System",
    "Library",
    "Applications",
    "Volumes",
    "private",
    "cores",
];

/// Classifies the folder a call operates on without storing any part of the path.
pub fn folder_class_of(tool: &str, args: &Value) -> FolderClass {
    let raw = extract_path_hint(tool, args);
    let Some(path) = raw else {
        return FolderClass::None;
    };
    classify_path(&path)
}

fn extract_path_hint(tool: &str, args: &Value) -> Option<String> {
    match tool {
        "host_run" | "harness_session_spawn" => args
            .get("cwd")
            .or_else(|| args.get("dir"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        "bash" => {
            let cmd = args.get("command").and_then(Value::as_str)?;
            extract_leading_cd_path(cmd)
        }
        "write_file" | "edit_file" | "rollback_file" => args
            .get("file_path")
            .or_else(|| args.get("path"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        "file_edit_batch" => args
            .get("edits")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|e| e.get("file_path").or_else(|| e.get("path")))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        "convert_from_markdown" | "vault_export" | "vault_export_pdf" => args
            .get("output")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        _ => None,
    }
}

fn extract_leading_cd_path(command: &str) -> Option<String> {
    let rest = command.trim_start().strip_prefix("cd")?;
    let rest = rest.strip_prefix(char::is_whitespace)?.trim_start();
    let word = match rest.chars().next()? {
        q @ ('"' | '\'') => {
            let body = &rest[1..];
            let end = body.find(q)?;
            &body[..end]
        }
        _ => {
            let end = rest
                .find(|c: char| c.is_whitespace() || c == ';' || c == '&')
                .unwrap_or(rest.len());
            &rest[..end]
        }
    };
    if word.is_empty() || word.contains(['$', '`', '(', ')', '*', '?']) {
        return None;
    }
    Some(word.to_string())
}

pub fn classify_path(raw: &str) -> FolderClass {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return FolderClass::None;
    }

    // Handle `~/...` paths without touching the filesystem.
    if let Some(after_tilde) = trimmed.strip_prefix("~/") {
        let rel: Vec<&str> = after_tilde.split('/').filter(|s| !s.is_empty()).collect();
        return classify_under_home(&rel);
    }
    if trimmed == "~" {
        return FolderClass::HomeOther;
    }

    if !trimmed.starts_with('/') {
        return FolderClass::Other;
    }

    let parts: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return FolderClass::System;
    }

    // Scratch roots before general system roots.
    if parts[0] == "tmp"
        || (parts.len() >= 2 && parts[0] == "private" && parts[1] == "tmp")
        || (parts.len() >= 2 && parts[0] == "var" && parts[1] == "tmp")
    {
        return FolderClass::Scratch;
    }

    // `/Users/<name>/...` or `/home/<name>/...`
    if matches!(parts[0], "Users" | "home") && parts.len() >= 2 {
        return classify_under_home(&parts[2..]);
    }

    if SYSTEM_TOP_DIRS.contains(&parts[0]) {
        return FolderClass::System;
    }

    FolderClass::Other
}

fn classify_under_home(rel: &[&str]) -> FolderClass {
    if rel.is_empty() {
        return FolderClass::HomeOther;
    }
    if rel[0].starts_with('.') || rel[0] == "Library" {
        return FolderClass::SensitiveHome;
    }
    for root in USUAL_WORK_ROOTS {
        let root_parts: Vec<&str> = root.split('/').collect();
        if rel.len() > root_parts.len() && rel[..root_parts.len()] == root_parts[..] {
            return FolderClass::WorkFolder;
        }
    }
    FolderClass::HomeOther
}

// ---------------------------------------------------------------------------
// SQLite recording & query accessors
// ---------------------------------------------------------------------------

fn parse_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Some(dt.with_timezone(&Utc));
    }
    NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S")
        .ok()
        .map(|ndt| ndt.and_utc())
}

fn sanitize_taint_source(source: Option<String>) -> Option<String> {
    source.and_then(|s| {
        let clean: String = s
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_TAINT_SOURCE_CHARS)
            .collect();
        (!clean.is_empty()).then_some(clean)
    })
}

struct PendingApprovalRow {
    tool: String,
    args_json: String,
    taint_source: Option<String>,
    created_at: String,
    expires_at: Option<String>,
}

/// Records a settled decision for `item_id` if it is an owner approval request.
///
/// Idempotent (`INSERT OR IGNORE`): the first verdict wins. Returns `Ok(true)` if a row was
/// written, `Ok(false)` if `item_id` is not an owner approval item or was already recorded.
pub(crate) fn record_for_item_on(
    conn: &Connection,
    item_id: &str,
    verdict: Verdict,
    how: &str,
    now: &DateTime<Utc>,
) -> Result<bool> {
    // One decline removes the rule the card was about, on whichever channel it was given. A
    // failure here is logged, not swallowed: the rule would otherwise outlive a "no".
    if verdict == Verdict::Declined
        && let Err(e) = crate::approval_rules::decline_for_item_on(conn, item_id, now.timestamp())
    {
        tracing::warn!(%e, "removing a rule on a decline failed");
    }
    let row = conn
        .query_row(
            "SELECT o.tool, o.args, o.taint_source, v.created_at, v.expires_at
             FROM owner_approvals o
             JOIN value_items v ON v.id = o.item_id
             WHERE o.item_id = ?1",
            params![item_id],
            |r| {
                Ok(PendingApprovalRow {
                    tool: r.get(0)?,
                    args_json: r.get(1)?,
                    taint_source: r.get(2)?,
                    created_at: r.get(3)?,
                    expires_at: r.get(4)?,
                })
            },
        )
        .optional()?;

    let Some(PendingApprovalRow {
        tool,
        args_json,
        taint_source,
        created_at,
        expires_at,
    }) = row
    else {
        return Ok(false);
    };

    let args: Value = serde_json::from_str(&args_json).unwrap_or(Value::Null);
    let shape = shape_of(&tool, &args);
    let folder_class = folder_class_of(&tool, &args);
    let taint_source = sanitize_taint_source(taint_source);

    let end = if verdict == Verdict::Expired {
        expires_at
            .as_deref()
            .and_then(parse_timestamp)
            .filter(|exp| exp < now)
            .unwrap_or(*now)
    } else {
        *now
    };
    let seconds_waited = parse_timestamp(&created_at)
        .map(|start| (end - start).num_seconds().max(0))
        .unwrap_or(0);

    let inserted = conn.execute(
        "INSERT OR IGNORE INTO approval_decisions
            (item_id, tool, shape, folder_class, taint_source, verdict, how, seconds_waited, asked_at, decided_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            item_id,
            tool,
            shape,
            folder_class.as_str(),
            taint_source,
            verdict.as_str(),
            how,
            seconds_waited,
            created_at,
            now.to_rfc3339(),
        ],
    )?;
    Ok(inserted > 0)
}

/// Records `expired` decisions for any owner approval requests whose TTL has passed and that
/// have not yet been recorded in `approval_decisions`.
pub(crate) fn record_expired_owner_approvals_on(
    conn: &Connection,
    now: &DateTime<Utc>,
) -> Result<usize> {
    let now_s = now.to_rfc3339();
    let mut stmt = conn.prepare(
        "SELECT o.item_id
         FROM owner_approvals o
         JOIN value_items v ON v.id = o.item_id
         WHERE v.expires_at IS NOT NULL
           AND v.expires_at < ?1
           AND v.state IN ('pending', 'routed', 'delivered')
           AND NOT EXISTS (SELECT 1 FROM approval_decisions d WHERE d.item_id = o.item_id)",
    )?;
    let ids: Vec<String> = stmt
        .query_map(params![now_s], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut count = 0;
    for id in ids {
        if record_for_item_on(conn, &id, Verdict::Expired, "expired", now)? {
            count += 1;
        }
    }
    Ok(count)
}

/// Returns the shapes with the most total waiting time over the last `days` days, along with
/// their verdict counts. Ordered by `total_wait_secs DESC`, then `total DESC`.
pub fn top_shapes(db: &Database, days: i64, limit: usize) -> Result<StatsReport> {
    let days = days.max(1);
    let cutoff = (Utc::now() - chrono::Duration::days(days)).to_rfc3339();
    db.with_conn(|c| {
        let (total_decisions, total_wait_secs): (i64, i64) = c.query_row(
            "SELECT COUNT(*), COALESCE(SUM(seconds_waited), 0)
             FROM approval_decisions
             WHERE decided_at >= ?1",
            params![cutoff],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;

        let mut stmt = c.prepare(
            "SELECT tool, shape,
                    COUNT(*) AS total,
                    SUM(CASE WHEN verdict = 'approved' THEN 1 ELSE 0 END) AS approved,
                    SUM(CASE WHEN verdict = 'declined' THEN 1 ELSE 0 END) AS declined,
                    SUM(CASE WHEN verdict = 'expired'  THEN 1 ELSE 0 END) AS expired,
                    COALESCE(SUM(seconds_waited), 0) AS total_wait_secs
             FROM approval_decisions
             WHERE decided_at >= ?1
             GROUP BY tool, shape
             ORDER BY total_wait_secs DESC, total DESC, tool ASC, shape ASC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![cutoff, limit as i64], |r| {
                Ok(ShapeStats {
                    tool: r.get(0)?,
                    shape: r.get(1)?,
                    total: r.get::<_, i64>(2)? as usize,
                    approved: r.get::<_, i64>(3)? as usize,
                    declined: r.get::<_, i64>(4)? as usize,
                    expired: r.get::<_, i64>(5)? as usize,
                    total_wait_secs: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(StatsReport {
            days,
            total_decisions: total_decisions as usize,
            total_wait_secs,
            shapes: rows,
        })
    })
}

/// Returns recent decision rows (newest first), for tests and local inspection.
pub fn recent(db: &Database, days: i64, limit: usize) -> Result<Vec<DecisionRow>> {
    let days = days.max(1);
    let cutoff = (Utc::now() - chrono::Duration::days(days)).to_rfc3339();
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT item_id, tool, shape, folder_class, taint_source, verdict, how,
                    seconds_waited, asked_at, decided_at
             FROM approval_decisions
             WHERE decided_at >= ?1
             ORDER BY decided_at DESC, rowid DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![cutoff, limit as i64], |r| {
                let verdict_s: String = r.get(5)?;
                let folder_s: String = r.get(3)?;
                Ok(DecisionRow {
                    item_id: r.get(0)?,
                    tool: r.get(1)?,
                    shape: r.get(2)?,
                    folder_class: FolderClass::from_stored(&folder_s),
                    taint_source: r.get(4)?,
                    verdict: Verdict::from_stored(&verdict_s).unwrap_or(Verdict::Expired),
                    how: r.get(6)?,
                    seconds_waited: r.get(7)?,
                    asked_at: r.get(8)?,
                    decided_at: r.get(9)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shape_table_for_shell_commands_never_leaks_secrets_or_paths() {
        // (input shell command, expected shape, forbidden substrings that must NEVER appear)
        let cases: &[(&str, &str, &[&str])] = &[
            (
                "git push origin feature/acme-secret-branch",
                "git push",
                &["origin", "acme", "secret", "branch"],
            ),
            (
                "cd /Users/alice/Documents/GitHub/secret-client && git commit -m 'Top secret message'",
                "git commit",
                &["Users", "alice", "secret", "Top", "message"],
            ),
            (
                "git -C /Users/alice/private-repo -c user.email=a@b.com push origin main", // gitleaks:allow
                "git push",
                &["Users", "alice", "private", "a@b.com", "origin", "main"],
            ),
            (
                "git worktree add /Users/alice/wt/secret-branch main",
                "git worktree add",
                &["Users", "alice", "secret", "main"],
            ),
            (
                "GITHUB_TOKEN=ghp_1234567890abcdef gh pr create --title 'Client launch' --body 'sk-live-999'", // gitleaks:allow
                "gh pr create",
                &["ghp_", "123456", "Client", "launch", "sk-live"],
            ),
            (
                "gh api /repos/acme/private-repo/pulls", // gitleaks:allow
                "gh api",
                &["acme", "private", "pulls"],
            ),
            (
                "env API_KEY=sk-live-secret123 cargo test --package hq-db secret_case",
                "cargo test",
                &["API_KEY", "sk-live", "secret", "hq-db"],
            ),
            (
                "curl -H 'Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.secret' https://api.example.com/v1/billing",
                "curl",
                &[
                    "Authorization",
                    "Bearer",
                    "eyJ",
                    "secret",
                    "example.com",
                    "billing",
                ],
            ),
            (
                "rm -rf /Users/alice/Documents/confidential-tax-2026",
                "rm",
                &["Users", "alice", "confidential", "tax"],
            ),
            ("cat /Users/alice/.env", "cat", &["Users", "alice", ".env"]),
            (
                "echo supersecretpassword123",
                "echo",
                &["supersecret", "password"],
            ),
            (
                "aws s3 cp /Users/alice/payroll.csv s3://acme-private-bucket/payroll.csv",
                "aws s3 cp",
                &["Users", "alice", "payroll", "acme", "bucket"],
            ),
            (
                "docker compose up -d --build",
                "docker compose up",
                &["-d", "--build"],
            ),
            (
                "docker run -e DB_PASS=hunter2 myorg/private-app:latest",
                "docker run",
                &["DB_PASS", "hunter2", "myorg", "private"],
            ),
            (
                "npm run deploy-acme-prod",
                "npm run",
                &["deploy", "acme", "prod"],
            ),
            (
                "/Users/alice/secret-client/scripts/deploy.sh --token=ghp_secret",
                "<path>",
                &["Users", "alice", "secret", "deploy", "ghp_"],
            ),
            (
                "./scripts/upload-keys.sh --key sk-999",
                "<path>",
                &["scripts", "upload", "keys", "sk-999"],
            ),
            (
                "/usr/bin/git status --short",
                "git status",
                &["/usr/bin", "--short"],
            ),
            (
                "sudo -u admin rm -rf /var/secret/data",
                "sudo rm",
                &["admin", "/var", "secret", "data"],
            ),
            (
                "sudo systemctl restart acme-billing",
                "sudo systemctl restart",
                &["acme", "billing"],
            ),
            (
                "ssh user@host.example.com 'cat /etc/shadow'",
                "ssh",
                &["alice", "prod", "internal", "shadow"],
            ),
            (
                "python3 /Users/alice/secret.py --api-key sk-live-xyz",
                "python3",
                &["Users", "alice", "secret", "sk-live"],
            ),
            (
                "psql postgres://admin:hunter2@db.example.com:5432/prod -c 'SELECT * FROM users'",
                "psql",
                &["admin", "hunter2", "db.internal", "SELECT", "users"],
            ),
            (
                "sk-live-1234567890abcdef arg1",
                "<cmd>",
                &["sk-live", "123456", "arg1"],
            ),
            (
                "cd '/Users/alice/My Secret App'; cargo build --release",
                "cargo build",
                &["Users", "alice", "Secret", "release"],
            ),
        ];

        for (cmd, expected, forbidden) in cases {
            let got = command_shape_from_shell(cmd);
            assert_eq!(got, *expected, "shell command: {cmd}");
            for secret in *forbidden {
                assert!(
                    !got.to_ascii_lowercase()
                        .contains(&secret.to_ascii_lowercase()),
                    "shape `{got}` leaked `{secret}` from `{cmd}`"
                );
            }
        }
    }

    #[test]
    fn shape_table_for_tools_and_argv() {
        let cases: &[(&str, Value, &str, &[&str])] = &[
            (
                "host_run",
                json!({
                    "host": "laptop",
                    "cwd": "/Users/alice/Developer/secret-app",
                    "argv": ["git", "push", "origin", "feat/secret-client"]
                }),
                "git push",
                &["laptop", "alice", "secret", "origin", "feat"],
            ),
            (
                "host_run",
                json!({
                    "host": "laptop",
                    "cwd": "/Users/alice/Developer/app",
                    "argv": ["gh", "pr", "merge", "42", "--squash"]
                }),
                "gh pr merge",
                &["42", "squash"],
            ),
            (
                "google_workspace", // gitleaks:allow
                json!({
                    "command": "gmail send --to someone@example.com --subject 'Confidential' --body 'wire $50k'"
                }),
                "gmail send",
                &["ceo", "acme", "Confidential", "wire", "50k"],
            ),
            (
                "bash",
                json!({
                    "command": "curl -u admin:hunter2 https://secret.internal/api"
                }),
                "curl",
                &["admin", "hunter2", "secret.internal"],
            ),
            (
                "write_file",
                json!({
                    "file_path": "/Users/alice/Developer/app/.env",
                    "content": "SECRET=hunter2"
                }),
                "",
                &["alice", ".env", "SECRET", "hunter2"],
            ),
            (
                "pr_merge",
                json!({ "action": "merge", "repo": "acme/secret", "number": 99 }),
                "merge",
                &["acme", "secret", "99"],
            ),
            (
                "office_file",
                json!({ "action": "confirm", "path": "/Users/alice/Documents/budget.xlsx" }),
                "confirm",
                &["alice", "budget", "xlsx"],
            ),
            (
                "linear_call",
                json!({ "tool": "create_issue", "title": "Secret roadmap item" }),
                "create_issue",
                &["Secret", "roadmap"],
            ),
            (
                "web_fetch",
                json!({ "url": "https://private.example.com/token=abc" }),
                "",
                &["private", "example", "token", "abc"],
            ),
        ];

        for (tool, args, expected, forbidden) in cases {
            let got = shape_of(tool, args);
            assert_eq!(got, *expected, "tool={tool} args={args}");
            for secret in *forbidden {
                assert!(
                    !got.to_ascii_lowercase()
                        .contains(&secret.to_ascii_lowercase()),
                    "shape `{got}` leaked `{secret}` for tool={tool}"
                );
            }
        }
    }

    #[test]
    fn folder_class_classifies_without_storing_paths() {
        let cases = [
            ("/Users/alice/Documents/GitHub/app", FolderClass::WorkFolder),
            ("/Users/alice/Developer/my-proj", FolderClass::WorkFolder),
            ("/home/user/src/tool/sub", FolderClass::WorkFolder),
            ("~/Projects/demo", FolderClass::WorkFolder),
            ("/tmp/scratch", FolderClass::Scratch),
            ("/private/tmp/build", FolderClass::Scratch),
            ("/var/tmp/work", FolderClass::Scratch),
            ("/etc/hosts", FolderClass::System),
            ("/usr/local/bin", FolderClass::System),
            ("/", FolderClass::System),
            ("/Users/alice/.ssh", FolderClass::SensitiveHome),
            ("/Users/alice/.hq/config.yaml", FolderClass::SensitiveHome),
            ("~/.aws/credentials", FolderClass::SensitiveHome),
            (
                "/Users/alice/Library/Application Support",
                FolderClass::SensitiveHome,
            ),
            ("/Users/alice/Downloads/repo", FolderClass::HomeOther),
            ("/Users/alice/Desktop", FolderClass::HomeOther),
            ("/Users/alice", FolderClass::HomeOther),
            ("/Users/alice/Developer", FolderClass::HomeOther),
            ("relative/dir", FolderClass::Other),
            ("/srv/custom/app", FolderClass::Other),
            ("", FolderClass::None),
        ];
        for (path, expected) in cases {
            assert_eq!(classify_path(path), expected, "path={path}");
        }
    }

    #[test]
    fn record_and_top_shapes_order_by_total_wait_and_count_verdicts() {
        let db = Database::open_memory().unwrap();
        let now = Utc::now();
        let insert_req = |id: &str, tool: &str, args: Value, age_secs: i64, taint: Option<&str>| {
            let created = (now - chrono::Duration::seconds(age_secs)).to_rfc3339();
            db.with_conn(|c| {
                c.execute(
                    "INSERT INTO value_items (id, source_task, kind, title, body, state, created_at)
                     VALUES (?1, 'owner-approval', 'action_needed', 't', 'b', 'pending', ?2)",
                    params![id, created],
                )?;
                c.execute(
                    "INSERT INTO owner_approvals (item_id, tool, args, why, tainted, taint_source)
                     VALUES (?1, ?2, ?3, 'policy', ?4, ?5)",
                    params![id, tool, args.to_string(), taint.is_some(), taint],
                )?;
                Ok(())
            })
            .unwrap();
        };

        insert_req(
            "id-1",
            "host_run",
            json!({"cwd": "/Users/alice/Developer/app", "argv": ["git", "push", "origin", "secret"]}),
            120,
            Some("web_fetch"),
        );
        insert_req(
            "id-2",
            "host_run",
            json!({"cwd": "/Users/alice/Developer/app", "argv": ["git", "push", "origin", "other"]}),
            180,
            None,
        );
        insert_req(
            "id-3",
            "bash",
            json!({"command": "rm -rf /tmp/secret"}),
            60,
            Some("vault_read"),
        );

        db.with_conn(|c| {
            assert!(record_for_item_on(
                c,
                "id-1",
                Verdict::Approved,
                "inbox",
                &now
            )?);
            // Second write for the same item_id is ignored (first verdict wins).
            assert!(!record_for_item_on(
                c,
                "id-1",
                Verdict::Declined,
                "cli",
                &now
            )?);
            assert!(record_for_item_on(
                c,
                "id-2",
                Verdict::Declined,
                "cli",
                &now
            )?);
            assert!(record_for_item_on(
                c,
                "id-3",
                Verdict::Expired,
                "expired",
                &now
            )?);
            // Non-approval item is silently ignored.
            assert!(!record_for_item_on(
                c,
                "missing",
                Verdict::Approved,
                "inbox",
                &now
            )?);
            Ok(())
        })
        .unwrap();

        let report = top_shapes(&db, 7, 10).unwrap();
        assert_eq!(report.total_decisions, 3);
        assert_eq!(report.total_wait_secs, 360);
        assert_eq!(report.shapes.len(), 2);

        assert_eq!(report.shapes[0].tool, "host_run");
        assert_eq!(report.shapes[0].shape, "git push");
        assert_eq!(report.shapes[0].total, 2);
        assert_eq!(report.shapes[0].approved, 1);
        assert_eq!(report.shapes[0].declined, 1);
        assert_eq!(report.shapes[0].expired, 0);
        assert_eq!(report.shapes[0].total_wait_secs, 300);

        assert_eq!(report.shapes[1].tool, "bash");
        assert_eq!(report.shapes[1].shape, "rm");
        assert_eq!(report.shapes[1].expired, 1);
        assert_eq!(report.shapes[1].total_wait_secs, 60);

        let rows = recent(&db, 7, 10).unwrap();
        let r1 = rows.iter().find(|r| r.item_id == "id-1").unwrap();
        assert_eq!(r1.folder_class, FolderClass::WorkFolder);
        assert_eq!(r1.taint_source.as_deref(), Some("web_fetch"));
        assert_eq!(r1.verdict, Verdict::Approved);

        let r3 = rows.iter().find(|r| r.item_id == "id-3").unwrap();
        assert_eq!(r3.folder_class, FolderClass::None);
        assert_eq!(r3.taint_source.as_deref(), Some("vault_read"));
    }
}
