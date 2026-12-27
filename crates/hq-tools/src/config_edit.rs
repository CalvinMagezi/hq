//! `config_edit`, `remote_mcp_add` and `remote_mcp_remove`: the owner changing a few settings
//! and the remote MCP servers from the chat, safely.
//!
//! What makes it safe, in order of how much each one matters:
//!
//! 1. **Only listed keys.** [`KEYS`] names every key the chat may set, with its type and range.
//!    Nothing under `governance`, no token or key, no origin list, no connector, no skill setting
//!    is in it, and a test fails if one is added. The few `agent_host.sandbox` keys are the one
//!    exception that can loosen what helpers reach; their card says so in words. A key that is not listed cannot be set, whatever
//!    the model says; the owner edits the file for it.
//! 2. **Only after the owner approved this exact call.** The approval layer sets the secret in
//!    [`crate::owner_attestation`] once the owner says yes; without it nothing is written.
//! 3. **Only the asked keys change.** The edit is line based, so comments and the rest of the file
//!    stay, and the new text is parsed and compared with the old one: any other difference, and
//!    nothing is written.
//! 4. **The result must load.** The candidate is loaded as the real config from a side file before
//!    it replaces anything, the old file is kept as `<file>.bak-<time>` (five newest), the swap is a
//!    rename, and the live file is loaded once more afterwards; if that fails the backup goes back.
//!
//! A remote MCP server is added from a chat without a key: a key typed there would sit in the
//! conversation history. The owner signs in to one on their own screen (`put_signed_in`). A URL that carries
//! credentials is refused. Its tools stay off for turns the owner did not type
//! (`live_user_turn_only: true`).

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::config::HqConfig;
use hq_core::config::safe_write::open_for_edit;
use hq_core::types::ValidationResult;
use serde_json::{Value, json};

use crate::owner_attestation;
use crate::task_lifecycle_settings::{edit_config_text, indent_of, is_blank_or_comment, locate};
use hq_tool_api::registry::HqTool;

pub const CONFIG_TOOL: &str = "config_edit";
pub const MCP_ADD_TOOL: &str = "remote_mcp_add";
pub const MCP_REMOVE_TOOL: &str = "remote_mcp_remove";

/// `<name>_call` and `<name>_discover` of these are HQ's own tools.
const TAKEN_NAMES: &[&str] = &["hq", "lockbox"];
/// How many `<file>.bak-<time>` copies are kept.
const BACKUPS_KEPT: usize = 5;
/// Most entries a list setting may hold, and the longest one.
const LIST_MAX_ITEMS: usize = 64;
const LIST_ITEM_MAX_CHARS: usize = 512;

/// What a key accepts.
#[derive(Debug, Clone, Copy)]
pub enum Ty {
    Bool,
    Choice(&'static [&'static str]),
    Int(i64, i64),
    List(ListKind),
}

/// What each entry of a list setting must be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    /// A host for the sandbox's egress allowlist (`name`, `*.name`, `name:port`).
    Domain,
    /// An absolute path or one under home (`~/...`), globs allowed.
    Path,
    /// A GitHub repository, `<owner>/<repo>` and nothing else.
    Repo,
    /// A Google account intake reads: `label[@computer[:folder]]`.
    IntakeAccount,
    /// A person's name.
    Name,
    /// An `egress.rules` line, `<folder> = <name>, <name>`.
    FolderRule,
}

/// One setting the chat may change.
#[derive(Debug, Clone, Copy)]
pub struct Key {
    pub path: &'static str,
    pub ty: Ty,
    pub what: &'static str,
}

/// Every key the chat may set. Add a row only for a setting that cannot widen what HQ may do,
/// reveal a secret or send the owner's words to a new place. The `agent_host.sandbox` rows are
/// an exception the owner asked for (changing a phone's helper sandbox without a cable): they can
/// loosen what helpers reach, so [`describe_config`] warns about each loosening on the card, and
/// a test keeps every other `agent_host` key (`readable`, `agent_readable`, ...) out. The other
/// exception is `agent_host.publish.merge.on_green`, merge on green for the repositories listed
/// (`hq_core::merge_on_green`): the owner's card is the opt-in, and it says in words what it
/// allows. The last two are the repository lists `github_write.repos` and
/// `agent_host.publish.repos` (2026-12-20): a refusal "that repository is not allowed" must have a
/// way through from a phone, and the card names the one repository and what it lets HQ do.
/// `agent_host.unsandboxed.trusted_hosts` (2026-12-25) is the owner's standing yes for a computer
/// that cannot sandbox at all; its card says so in capitals.
/// `agent_host.open_hosts` (2026-12-27) is the owner's standing yes for work on a computer of
/// theirs (`crate::open_computers`); its card says in capitals what stops asking.
/// `egress.rules` can tighten or loosen who reads a folder, so its card says which way loosens.
/// `night_tests.repos` (2026-12-27) lets HQ start helpers by itself at night
/// (docs/NIGHT_TESTS.md): listing a repository is the opt-in, and the card says so in capitals.
pub const KEYS: &[Key] = &[
    Key {
        path: "daemon.memory_recall",
        ty: Ty::Choice(&["shadow", "query", "recent", "off"]),
        what: "how what HQ remembers reaches a chat (query: only what fits the message)",
    },
    Key {
        path: "agent.read_script",
        ty: Ty::Bool,
        what: "let a chat reply make several reads with one short read-only script, so a chain of reads costs one model call",
    },
    Key {
        path: "context_fold.stable_prompt",
        ty: Ty::Bool,
        what: "keep the system prompt the same every turn (memories and the tool list go in a note), so a provider's cache keeps the chat history",
    },
    Key {
        path: "context_fold.stable_tools",
        ty: Ty::Bool,
        what: "keep the tool list the same when HQ loads a tool mid-reply, so a provider's cache keeps the chat (the tool is run through call_tool)",
    },
    Key {
        path: "context_fold.topic_aware",
        ty: Ty::Bool,
        what: "when the chat folds, keep a section per topic in the summary and keep the newest stretch of the topic the owner is in as it was said (off: fold by age and size only)",
    },
    Key {
        path: "topics.route",
        ty: Ty::Choice(&["off", "shadow", "card"]),
        what: "work out which topic each message is about on this device (card, the default: also give HQ a short note of links when it is sure; shadow: only write down the guess; off: neither)",
    },
    Key {
        path: "topics.classify",
        ty: Ty::Bool,
        what: "tidy the chat while the owner is away: sort read chat into topics and fold it behind cards with Undo (the messages go to the fold model, as chat folds do)",
    },
    Key {
        path: "topics.classify_calls_per_day",
        ty: Ty::Int(1, 100),
        what: "most sorting calls to the model in any 24 hours while tidying the chat",
    },
    Key {
        path: "topics.fold_after_minutes",
        ty: Ty::Int(5, 1440),
        what: "minutes of quiet before a topic folds out of the main chat",
    },
    Key {
        path: "topics.settle_after_days",
        ty: Ty::Int(1, 90),
        what: "quiet days before a topic settles back into the chat",
    },
    Key {
        path: "daemon.collection_tip",
        ty: Ty::Bool,
        what: "the weekly inbox tip that brings up one saved note matching open tasks",
    },
    Key {
        path: "daemon.tool_failure_digest",
        ty: Ty::Bool,
        what: "the weekly inbox digest of recurring tool failures",
    },
    Key {
        path: "daemon.adoption_digest",
        ty: Ty::Bool,
        what: "the weekly digest of how HQ was used (stays on this device)",
    },
    Key {
        path: "daemon.backup_digest",
        ty: Ty::Bool,
        what: "the weekly reminder when there is no recent backup",
    },
    Key {
        path: "daemon.finance_nudge",
        ty: Ty::Bool,
        what: "the weekly reminder to review finance rows",
    },
    Key {
        path: "daemon.helper_setup_offer",
        ty: Ty::Bool,
        what: "the one-time offer to set up the free coding helpers",
    },
    Key {
        path: "daemon.inbox_tidy",
        ty: Ty::Bool,
        what: "the daily tidy that moves stale helper requests out of Needs you",
    },
    Key {
        path: "daemon.daily_brief",
        ty: Ty::Bool,
        what: "the daily card with the next step of each focus lane",
    },
    Key {
        path: "daemon.reminders",
        ty: Ty::Bool,
        what: "firing the reminders the owner set",
    },
    Key {
        path: "agent_host.sandbox.mode",
        ty: Ty::Choice(&["process", "none"]),
        what: "whether coding helpers run in a sandbox at all (process, strongly recommended; none: no confinement)",
    },
    Key {
        path: "agent_host.sandbox.profile",
        ty: Ty::Choice(&["open", "strict"]),
        what: "how tightly the sandbox holds coding helpers (open: the machine minus HQ's own files; strict: listed reads and writes, network only to allow_domains)",
    },
    Key {
        path: "agent_host.sandbox.hide_credentials",
        ty: Ty::Bool,
        what: "keep ssh, cloud, gh and other credential folders out of coding helpers' reach under the open profile",
    },
    Key {
        path: "agent_host.sandbox.strict_paths",
        ty: Ty::List(ListKind::Path),
        what: "folders whose helpers always run strict, whatever the profile says (paths or globs such as ~/clients/*)",
    },
    Key {
        path: "agent_host.sandbox.allow_domains",
        ty: Ty::List(ListKind::Domain),
        what: "hosts a strict-sandboxed helper may reach besides the model API and HQ (name, *.name or name:port)",
    },
    Key {
        path: "agent_host.unsandboxed.trusted_hosts",
        ty: Ty::List(ListKind::Name),
        what: "computers, by their host name, where any session on your HQ connector may start a helper with no sandbox and no card. For a machine that cannot sandbox. Empty: only your own chat can, with a card each time",
    },
    Key {
        path: "agent_host.open_hosts",
        ty: Ty::List(ListKind::Name),
        what: "computers, by their host name, that are open to HQ: commands, files, typing, screen steps and helpers from your own chat run there with no card. Payments, messages, deletes outside a project and tapping a phone by hand still ask",
    },
    Key {
        path: "agent_host.publish.merge.on_green",
        ty: Ty::List(ListKind::Repo),
        what: "repositories where HQ merges a green pull request of its own pipeline with no card (an hq/ branch whose latest independent review approved, every check passed, no CI, security, migration or app release file changed; at most a few a day). Empty: every merge waits for your card",
    },
    Key {
        path: "intake.accounts",
        ty: Ty::List(ListKind::IntakeAccount),
        what: "the Google accounts HQ reads meetings and calendars from, each as label, label@computer or label@computer:gws-folder. Empty: nothing is read",
    },
    Key {
        path: "intake.owner_names",
        ty: Ty::List(ListKind::Name),
        what: "the names meeting notes call you by, so your actions can be told from other people's",
    },
    Key {
        path: "github_write.repos",
        ty: Ty::List(ListKind::Repo),
        what: "repositories HQ may push commits and open pull requests to with its own GitHub login (github_write). A repository not listed is refused",
    },
    Key {
        path: "agent_host.publish.repos",
        ty: Ty::List(ListKind::Repo),
        what: "repositories whose branches HQ's helpers may publish as pull requests without a card each time. A repository not listed asks you first (when asking is on) or is refused",
    },
    Key {
        path: "egress.rules",
        ty: Ty::List(ListKind::FolderRule),
        what: "which providers may read which vault folders, one line per folder such as `Notebooks/Finances = anthropic` or `Family = local` (empty: no limits)",
    },
    Key {
        path: NIGHT_REPOS_KEY,
        ty: Ty::List(ListKind::Repo),
        what: "projects HQ tests by itself at night on fresh copies and files what it finds (empty: no night testing)",
    },
    Key {
        path: "night_tests.computers",
        ty: Ty::List(ListKind::Name),
        what: "computers, by host name, that night tests may run on (empty: every connected computer)",
    },
    Key {
        path: "night_tests.start_hour",
        ty: Ty::Int(0, 23),
        what: "hour on the owner's clock from which night test runs start, for five hours",
    },
    Key {
        path: "night_tests.runs_per_night",
        ty: Ty::Int(1, 12),
        what: "most night test runs that reach an end in one night",
    },
    Key {
        path: "night_tests.min_allowance_left",
        ty: Ty::Int(0, 95),
        what: "night tests use a coding agent only while at least this percentage of its allowance is left",
    },
];

/// The key named `path`, if the chat may set it.
pub fn key(path: &str) -> Option<&'static Key> {
    KEYS.iter().find(|k| k.path == path)
}

/// Whether a call to `config_edit` changes anything (so it needs the owner).
pub fn changes_config(args: &Value) -> bool {
    args.get("action").and_then(Value::as_str) != Some("get")
}

// ----- values -----

/// The value as one line of YAML and as a YAML value, after checking it against the key's type.
fn typed(key: &Key, value: &Value) -> Result<(String, serde_yaml::Value)> {
    match key.ty {
        Ty::Bool => match value.as_bool() {
            Some(b) => Ok((b.to_string(), b.into())),
            None => bail!("{} is true or false", key.path),
        },
        Ty::Choice(options) => match value.as_str() {
            Some(s) if options.contains(&s) => Ok((s.to_string(), s.into())),
            _ => bail!("{} is one of: {}", key.path, options.join(", ")),
        },
        Ty::Int(min, max) => match value.as_i64() {
            Some(n) if (min..=max).contains(&n) => Ok((n.to_string(), n.into())),
            _ => bail!("{} is a whole number from {min} to {max}", key.path),
        },
        Ty::List(kind) => typed_list(key, kind, value),
    }
}

/// A list of strings, each checked, rendered as one flow line of JSON strings (valid YAML that
/// survives `*`, `#`, `:` and the rest inside a path).
fn typed_list(key: &Key, kind: ListKind, value: &Value) -> Result<(String, serde_yaml::Value)> {
    let Some(items) = value.as_array() else {
        bail!("{} is a list of strings", key.path);
    };
    if items.len() > LIST_MAX_ITEMS {
        bail!("{} holds at most {LIST_MAX_ITEMS} entries", key.path);
    }
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let Some(s) = item.as_str().map(str::trim) else {
            bail!("{} is a list of strings", key.path);
        };
        if let Err(why) = check_item(kind, s) {
            bail!("{}: `{s}` {why}", key.path);
        }
        if !out.iter().any(|o| o == s) {
            out.push(s.to_string());
        }
    }
    let rendered = format!(
        "[{}]",
        out.iter()
            .map(|s| serde_json::to_string(s).unwrap_or_default())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let yaml = serde_yaml::Value::Sequence(out.into_iter().map(Into::into).collect());
    Ok((rendered, yaml))
}

fn check_item(kind: ListKind, s: &str) -> std::result::Result<(), &'static str> {
    if s.is_empty() || s.chars().count() > LIST_ITEM_MAX_CHARS {
        return Err("is empty or too long");
    }
    if s.chars().any(char::is_control) {
        return Err("holds a control character");
    }
    match kind {
        ListKind::Domain if !hq_core::config::valid_allow_domain(s) => {
            Err("is not a host name (name, *.name or name:port, no scheme or path)")
        }
        ListKind::Path if !(s.starts_with('/') || s.starts_with("~/")) => {
            Err("is not an absolute path or one under ~/")
        }
        ListKind::FolderRule if !valid_folder_rule(s) => {
            Err("is not `<folder> = <name>, <name>` (or `<folder> = local`)")
        }
        ListKind::IntakeAccount => hq_core::config::parse_intake_account(s).map(|_| ()),
        ListKind::Name if s.chars().count() > 80 => Err("is too long for a name"),
        ListKind::Repo
            if !hq_core::publish_check::repo_slug_of_url(s)
                .is_some_and(|slug| slug.eq_ignore_ascii_case(s)) =>
        {
            Err("is not an <owner>/<repo> name")
        }
        _ => Ok(()),
    }
}

/// A folder inside the vault and, after `=`, who may read it. The `=` is required from the chat,
/// so a card never hides "only this machine" in a missing word.
fn valid_folder_rule(line: &str) -> bool {
    let (folder, names) = hq_core::config::split_egress_rule(line);
    line.contains('=')
        && !folder.is_empty()
        && !folder.split(['/', '\\']).any(|p| p == "..")
        && !names.is_empty()
        && names.iter().all(|n| !n.contains(char::is_whitespace))
}

/// The value in force for `path`, read from the file as the real config.
fn current(file: &Path, path: &str) -> Value {
    let Ok(config) = HqConfig::load_from_path(file) else {
        return Value::Null;
    };
    let mut at = serde_json::to_value(&config).unwrap_or(Value::Null);
    for part in path.split('.') {
        at = at.get(part).cloned().unwrap_or(Value::Null);
    }
    at
}

fn show(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "its default".to_string(),
        other => other.to_string(),
    }
}

// ----- the safe write -----

/// What a committed change left behind.
#[derive(Debug)]
pub struct Committed {
    pub backup: Option<PathBuf>,
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config.yaml".to_string());
    path.with_file_name(format!("{name}{suffix}"))
}

fn backups(path: &Path) -> Vec<(u128, PathBuf)> {
    let Some(dir) = path.parent() else {
        return Vec::new();
    };
    let prefix = format!(
        "{}.bak-",
        path.file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default()
    );
    let mut found: Vec<(u128, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let stamp = name.strip_prefix(&prefix)?.parse::<u128>().ok()?;
            Some((stamp, e.path()))
        })
        .collect();
    found.sort();
    found
}

/// Replace the config file with `text`, keeping the old one, and put the old one back if the new
/// one does not load. Nothing is touched when `text` does not load as a config.
pub fn commit(path: &Path, text: &str) -> Result<Committed> {
    commit_with(path, text, |p| HqConfig::load_from_path(p).map(drop))
}

/// [`commit`] with the load check passed in, so a test can make the reload after the swap fail.
fn commit_with(path: &Path, text: &str, load: impl Fn(&Path) -> Result<()>) -> Result<Committed> {
    if let Some(parent) = path.parent() {
        hq_core::fs_private::create_private_dir_all(parent)?;
    }
    let side = sibling(path, &format!(".check-{}", std::process::id()));
    hq_core::fs_private::write_private(&side, text)?;
    let loads = load(&side);
    let _ = std::fs::remove_file(&side);
    if let Err(e) = loads {
        bail!("the edit would leave a config that does not load ({e}), so nothing was written");
    }

    let backup = if path.exists() {
        let stamp = chrono::Utc::now().timestamp_millis().unsigned_abs();
        let target = sibling(path, &format!(".bak-{stamp}"));
        hq_core::fs_private::copy_private(path, &target)?;
        Some(target)
    } else {
        None
    };
    let staged = sibling(path, &format!(".new-{}", std::process::id()));
    hq_core::fs_private::write_private(&staged, text)?;
    std::fs::rename(&staged, path)?;

    if let Err(e) = load(path) {
        match &backup {
            Some(b) => {
                let _ = hq_core::fs_private::copy_private(b, path);
            }
            None => {
                let _ = std::fs::remove_file(path);
            }
        }
        bail!("the new config did not load after it was written ({e}); the old one is back");
    }
    let all = backups(path);
    if all.len() > BACKUPS_KEPT {
        for (_, old) in &all[..all.len() - BACKUPS_KEPT] {
            let _ = std::fs::remove_file(old);
        }
    }
    Ok(Committed { backup })
}

// ----- config_edit -----

pub struct ConfigEditTool;

#[async_trait]
impl HqTool for ConfigEditTool {
    fn name(&self) -> &str {
        CONFIG_TOOL
    }

    fn description(&self) -> &str {
        "Read or change a few of HQ's own settings from the chat. `get` lists the settings this \
         tool may change, with what each does and its current value. `set` changes one (`key`, \
         `value`) and waits for the owner's approval. Anything not listed (secrets, governance, \
         origins, tokens) is never changed here; the owner edits the config file for those. The \
         old file is kept as a backup and put back if the new one does not load."
    }

    fn search_hint(&self) -> Option<&str> {
        Some("change an HQ setting, turn a weekly digest or nudge on or off, memory recall mode")
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["action"],
            "properties": {
                "action": {"type": "string", "enum": ["get", "set"]},
                "key": {"type": "string", "enum": KEYS.iter().map(|k| k.path).collect::<Vec<_>>(),
                    "description": "The setting to change (set only)"},
                "value": {"description": "The new value, of the type `get` shows for that key (set only)"}
            }
        })
    }

    fn category(&self) -> &str {
        "config"
    }

    async fn validate(&self, args: &Value) -> ValidationResult {
        if !changes_config(args) {
            return ValidationResult::ok();
        }
        ValidationResult::of(requested(args).and_then(|(key, value)| typed(key, &value)))
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        run_config(&HqConfig::config_file_path(), &args)
    }
}

fn run_config(path: &Path, args: &Value) -> Result<Value> {
    match args.get("action").and_then(Value::as_str) {
        Some("get") => {
            let settings: Vec<Value> = KEYS
                .iter()
                .map(|k| {
                    let ty = match k.ty {
                        Ty::Bool => json!("true or false"),
                        Ty::Choice(o) => json!(o),
                        Ty::Int(a, b) => json!(format!("whole number {a} to {b}")),
                        Ty::List(ListKind::Domain) => json!("list of host names (name, *.name or name:port)"),
                        Ty::List(ListKind::Path) => json!("list of absolute or ~/ paths, globs allowed"),
                        Ty::List(ListKind::Repo) => json!("list of <owner>/<repo> names"),
                        Ty::List(ListKind::FolderRule) => {
                            json!("list of \"<folder> = <provider or agent>, ...\" lines (local: this machine only)")
                        }
                        Ty::List(ListKind::IntakeAccount) => json!("list of label, label@computer or label@computer:folder"),
                        Ty::List(ListKind::Name) => json!("list of names"),
                    };
                    json!({"key": k.path, "value": current(path, k.path), "accepts": ty, "what": k.what})
                })
                .collect();
            Ok(json!({"settings": settings}))
        }
        Some("set") => {
            owner_attestation::require(args)?;
            let (key, value) = requested(args)?;
            let (before, now, done) = write_key(path, key, &value)?;
            Ok(json!({
                "success": true,
                "key": key.path,
                "was": before,
                "now": now,
                "backup": done.backup.map(|b| b.display().to_string()),
                "note": reload_note(key)
            }))
        }
        Some(other) => bail!("unknown action: {other}"),
        None => bail!("missing action"),
    }
}

/// Change one listed key in the config file, safely (see the module notes): the value is checked
/// against the key's type, only that key changes, and the result must load. Returns the value
/// before, the value now and what the commit kept.
///
/// This does not ask anyone. The chat tool calls it only after the owner approved the call; the
/// settings cards call it from the owner's tap on the card, which is the approval.
pub fn write_key(path: &Path, key: &Key, value: &Value) -> Result<(Value, Value, Committed)> {
    let (rendered, yaml) = typed(key, value)?;
    let parts: Vec<&str> = key.path.split('.').collect();
    let before = current(path, key.path);
    let (content, _held) = open_for_edit(path)?;
    let text = edit_config_text(&content, &[(&parts, rendered, yaml)])?;
    let done = commit(path, &text)?;
    let now = current(path, key.path);
    Ok((before, now, done))
}

/// The lists of computers that hold a standing yes: unsandboxed helpers for a connector, and
/// open to HQ.
const STANDING_HOST_KEYS: &[&str] = &[
    "agent_host.unsandboxed.trusted_hosts",
    "agent_host.open_hosts",
];
const NIGHT_REPOS_KEY: &str = "night_tests.repos";

/// Stop everything: empties both lists of computers that run something with no card. Returns how
/// many entries were on them. Nothing is written for a list that was already empty.
pub fn forget_trusted_hosts() -> Result<usize> {
    forget_trusted_hosts_in(&HqConfig::config_file_path())
}

fn forget_trusted_hosts_in(path: &Path) -> Result<usize> {
    let mut forgotten = 0;
    for name in STANDING_HOST_KEYS {
        forgotten += empty_list_in(path, name)?;
    }
    Ok(forgotten)
}

/// Stop everything: ends night testing, the standing yes to helpers HQ starts by itself. Returns
/// how many repositories were listed.
pub fn forget_night_tests() -> Result<usize> {
    empty_list_in(&HqConfig::config_file_path(), NIGHT_REPOS_KEY)
}

fn empty_list_in(path: &Path, name: &str) -> Result<usize> {
    let Some(key) = key(name) else {
        bail!("{name} is not a setting HQ knows");
    };
    let held = current(path, key.path).as_array().map_or(0, Vec::len);
    if held > 0 {
        write_key(path, key, &json!([]))?;
    }
    Ok(held)
}

/// The value in force for a listed key in the real config file, `null` when it cannot be read.
pub fn read_key(key: &Key) -> Value {
    current(&HqConfig::config_file_path(), key.path)
}

/// When a change takes effect, in the owner's words.
fn reload_note(key: &Key) -> &'static str {
    if key.path.starts_with(SANDBOX_PREFIX) {
        "Helpers started or resumed from now on get the new sandbox: every launch reads the config \
         file again, with no restart. Helpers already running keep the sandbox they started with \
         until they are stopped and resumed."
    } else {
        "The daemon reloads the config file by itself."
    }
}

const SANDBOX_PREFIX: &str = "agent_host.sandbox.";

/// A plain warning for a sandbox change that loosens what helpers reach, for the card.
fn sandbox_warning(key: &Key, rendered: &str) -> Option<&'static str> {
    match (key.path, rendered) {
        ("egress.rules", _) => Some(
            "This decides which model providers and outside agents may read your notes in those \
             folders. Removing a rule, or adding a name to one, lets more of your words leave this \
             machine.",
        ),
        ("agent_host.sandbox.mode", "none") => Some(
            "WARNING: this turns the sandbox off. Helpers would run with no confinement at all: \
             they could read HQ's own host token, every credential on the machine and reach any \
             network. Keep `process` unless you are certain.",
        ),
        ("agent_host.sandbox.profile", "open") => Some(
            "This loosens every helper started from now on: they can read and write the whole \
             machine and reach any network, only HQ's own files stay out of reach.",
        ),
        ("agent_host.sandbox.hide_credentials", "false") => Some(
            "This loosens every helper started from now on: under the open profile they can read \
             your ssh keys, cloud and gh logins, and anything they read they can send anywhere.",
        ),
        ("agent_host.unsandboxed.trusted_hosts", list) if list != "[]" => Some(
            "THIS ALLOWS UNSANDBOXED HELPERS WITH NO CARD. On each computer listed, any session on \
             your HQ connector can start a helper with no sandbox, which can read every file and \
             saved login there and reach any network. Stop everything takes this back, and so does \
             removing the computer from the list.",
        ),
        ("agent_host.open_hosts", list) if list != "[]" => Some(
            "THIS STOPS MOST CARDS FOR EACH COMPUTER LISTED. Commands, files, typing, screen steps \
             and helpers from your own chat run there without asking, helpers with no sandbox. A \
             web page or mail that fools HQ could run a command there. On a phone's own Linux that \
             reaches the whole phone. Payments, messages, deletes outside a project, sending keys \
             out and tapping the phone by hand still ask, judged from the words of a command, which \
             a script can hide. Stop everything takes this back, and so does removing the computer.",
        ),
        (NIGHT_REPOS_KEY, list) if list != "[]" => Some(
            "THIS LETS HQ START HELPERS WITHOUT ASKING. Every night HQ starts coding helpers on \
             your connected computers, using your agents' allowance, to attack and use a fresh \
             copy of each repository listed. They are told to change nothing outside their own \
             copy, never to push or publish and only to report. HQ files what they find as tasks \
             and tells you in the morning. Set the list to empty to stop.",
        ),
        ("agent_host.publish.merge.on_green", list) if list != "[]" => Some(
            "THIS ALLOWS MERGES WITH NO CARD. In the repositories listed, when HQ's own pipeline's \
             pull request has an approving independent review, every check green and touches no CI, \
             security, migration or app release file, HQ merges it by itself, at most a few in 24 \
             hours, and logs each one. Your card is no longer asked for those. Everything else \
             still waits for you. Remove the repository to turn it off.",
        ),
        ("intake.accounts", list) if list != "[]" => Some(
            "This lets HQ read the calendar and meeting notes of each account listed, by running \
             fixed read-only gws calls on the named computer, with no further card. Remove an \
             entry to stop.",
        ),
        ("github_write.repos", list) if list != "[]" => Some(
            "This lets HQ push commits and open pull requests to each repository listed, with your \
             GitHub login on the computer. Every push still asks your card; only the repository \
             being refused ends. Remove a repository to take that away.",
        ),
        ("agent_host.publish.repos", list) if list != "[]" => Some(
            "This lets HQ's helpers publish their branches as pull requests in each repository \
             listed. It never merges, never touches the default branch and never publishes CI \
             files. Remove a repository to take that away.",
        ),
        ("agent_host.sandbox.allow_domains", _) => Some(
            "Strict-sandboxed helpers will be able to reach exactly the hosts listed, besides the \
             model API and HQ.",
        ),
        _ => None,
    }
}

fn requested(args: &Value) -> Result<(&'static Key, Value)> {
    let name = args
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("set needs a key"))?;
    let Some(key) = key(name) else {
        bail!(
            "`{name}` is not a setting this tool may change. Call it with action get to see the \
             list; anything else is edited in the config file by the owner."
        );
    };
    let value = args
        .get("value")
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("set needs a value"))?;
    Ok((key, value))
}

/// What a `config_edit` call would do, for the owner's approval card.
/// The setting and its new value, for an approval card. The value it has now is in the request's
/// description, read when the request was made.
pub fn summary(args: &Value) -> Option<Vec<(&'static str, String)>> {
    let (key, value) = requested(args).ok()?;
    let (rendered, _) = typed(key, &value).ok()?;
    Some(vec![
        ("Setting", key.path.to_string()),
        ("New value", rendered),
    ])
}

pub fn describe_config(args: &Value) -> Option<String> {
    let (key, value) = requested(args).ok()?;
    let (rendered, _) = typed(key, &value).ok()?;
    let was = show(&current(&HqConfig::config_file_path(), key.path));
    let mut text = format!(
        "If approved, it changes `{}` ({}) from {was} to {rendered} in the config file. The old \
         file is kept as a backup.",
        key.path, key.what
    );
    if let Some(warning) = sandbox_warning(key, &rendered) {
        text.push(' ');
        text.push_str(warning);
    }
    Some(text)
}

// ----- remote MCP servers -----

/// A server name that is safe to use as a tool-name prefix and a YAML scalar.
fn valid_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Whether a remote server may be called `name`.
pub fn check_server_name(name: &str) -> Result<()> {
    if !valid_name(name) {
        bail!(
            "name is 1 to 32 characters: lowercase letters, digits and underscores, starting with a letter"
        );
    }
    if TAKEN_NAMES.contains(&name) {
        bail!("HQ has tools of its own called {name}: choose another name");
    }
    Ok(())
}

/// A URL for a remote server: https (or http to this machine), no credentials in it.
fn checked_url(raw: &str) -> Result<url::Url> {
    let url = url::Url::parse(raw.trim()).map_err(|e| anyhow::anyhow!("not a URL: {e}"))?;
    let host = url.host_str().unwrap_or_default().to_string();
    let local = host == "localhost" || host == "127.0.0.1" || host == "::1" || host == "[::1]";
    match url.scheme() {
        "https" => {}
        "http" if local => {}
        _ => bail!("the URL must be https (http only for this machine)"),
    }
    if host.is_empty() {
        bail!("the URL has no host");
    }
    if !url.username().is_empty() || url.password().is_some() {
        bail!(
            "the URL carries a username or password; keys are never put in a chat. Put the key in the config file yourself, then ask again"
        );
    }
    if let Some(q) = url.query() {
        let q = q.to_lowercase();
        if ["key", "token", "secret", "auth", "password", "sig"]
            .iter()
            .any(|w| q.contains(w))
        {
            bail!(
                "the URL's query looks like it carries a credential; keys are never put in a chat. Put the key in the config file yourself, then ask again"
            );
        }
    }
    if url.fragment().is_some() {
        bail!("the URL has a fragment");
    }
    Ok(url)
}

fn server_args(args: &Value) -> Result<(String, url::Url)> {
    let name = args.get("name").and_then(Value::as_str).unwrap_or_default();
    check_server_name(name)?;
    let url = checked_url(args.get("url").and_then(Value::as_str).unwrap_or_default())?;
    Ok((name.to_string(), url))
}

/// The line index of the top-level list key `key` (`remote_mcp`, `self_tools`).
fn list_line(lines: &[String], key: &str) -> Option<usize> {
    locate(lines, 0, lines.len(), 0, key)
}

/// The `- name:` first line of the entry called `name` at or after `from`, and its dash indent.
fn entry_start(lines: &[String], from: usize, to: usize, name: &str) -> Option<(usize, usize)> {
    let plain = format!("name: {name}");
    let double = format!("name: \"{name}\"");
    let single = format!("name: '{name}'");
    (from..to).find_map(|i| {
        let line = &lines[i];
        if is_blank_or_comment(line) {
            return None;
        }
        let indent = indent_of(line);
        let rest = line[indent..].strip_prefix("- ")?.trim_start();
        let rest = rest.split(" #").next().unwrap_or("").trim_end();
        (rest == plain || rest == double || rest == single).then_some((i, indent))
    })
}

/// One past the last line of the list entry whose dash is at `i` with `indent`.
fn entry_end(lines: &[String], i: usize, indent: usize, to: usize) -> usize {
    let mut end = i + 1;
    let mut j = i + 1;
    while j < to {
        let line = &lines[j];
        if is_blank_or_comment(line) {
            j += 1;
            continue;
        }
        if indent_of(line) > indent {
            j += 1;
            end = j;
        } else {
            break;
        }
    }
    end
}

fn parse(text: &str) -> Result<serde_yaml::Value> {
    if text.trim().is_empty() {
        return Ok(serde_yaml::Value::Null);
    }
    serde_yaml::from_str(text).map_err(|e| anyhow::anyhow!("the config file does not parse: {e}"))
}

fn entries_of(root: &serde_yaml::Value, key: &str) -> Vec<serde_yaml::Value> {
    root.get(key)
        .and_then(|v| v.as_sequence())
        .cloned()
        .unwrap_or_default()
}

fn names_in(root: &serde_yaml::Value, key: &str) -> Vec<String> {
    entries_of(root, key)
        .iter()
        .filter_map(|e| e.get("name").and_then(|n| n.as_str()).map(str::to_string))
        .collect()
}

/// `content` with a server added to `remote_mcp`, or why it cannot be done safely.
pub fn add_server_text(content: &str, name: &str, url: &str) -> Result<String> {
    let mut entry = serde_yaml::Mapping::new();
    entry.insert("name".into(), name.into());
    entry.insert("url".into(), url.into());
    entry.insert("live_user_turn_only".into(), true.into());
    add_entry_text(content, "remote_mcp", "remote MCP server", name, &entry)
}

/// `content` with `entry` (its first key `name`) added to the top-level list `key`, or why it
/// cannot be done safely. Everything else in the file stays byte for byte, and the result is
/// parsed again and compared with what was expected, so an edit that would change more than the
/// one entry writes nothing.
pub fn add_entry_text(
    content: &str,
    key: &str,
    what: &str,
    name: &str,
    entry: &serde_yaml::Mapping,
) -> Result<String> {
    let before = parse(content)?;
    if names_in(&before, key).iter().any(|n| n == name) {
        bail!("a {what} called `{name}` already exists");
    }
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    let body = serde_yaml::to_string(entry)
        .map_err(|e| anyhow::anyhow!("could not write the entry: {e}"))?;
    let item = |pad: usize| -> Vec<String> {
        let p = " ".repeat(pad);
        body.lines()
            .enumerate()
            .map(|(i, l)| {
                if i == 0 {
                    format!("{p}- {l}")
                } else {
                    format!("{p}  {l}")
                }
            })
            .collect()
    };
    let header = format!("{key}:");
    match list_line(&lines, key) {
        None => {
            lines.push(header);
            lines.extend(item(2));
        }
        Some(i) => {
            let rest = lines[i][header.len()..]
                .split(" #")
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
            let end = list_block_end(&lines, i);
            if rest == "[]" || rest == "~" || rest == "null" {
                lines[i] = header;
                let new = item(2);
                for (k, l) in new.into_iter().enumerate() {
                    lines.insert(i + 1 + k, l);
                }
            } else if rest.is_empty() {
                let pad = (i + 1..end)
                    .find(|&j| !is_blank_or_comment(&lines[j]))
                    .map(|j| indent_of(&lines[j]))
                    .unwrap_or(2);
                let new = item(pad);
                for (k, l) in new.into_iter().enumerate() {
                    lines.insert(end + k, l);
                }
            } else {
                bail!("`{key}` is written on one line in the config file; edit it there");
            }
        }
    }
    let mut text = lines.join("\n");
    text.push('\n');
    let mut expected = before;
    if expected.is_null() {
        expected = serde_yaml::Value::Mapping(Default::default());
    }
    let map = expected
        .as_mapping_mut()
        .ok_or_else(|| anyhow::anyhow!("the config file's top level is not a mapping"))?;
    let list = map
        .entry(key.into())
        .or_insert_with(|| serde_yaml::Value::Sequence(Vec::new()));
    if list.is_null() {
        *list = serde_yaml::Value::Sequence(Vec::new());
    }
    list.as_sequence_mut()
        .ok_or_else(|| anyhow::anyhow!("`{key}` is not a list"))?
        .push(serde_yaml::Value::Mapping(entry.clone()));
    if parse(&text)? != expected {
        bail!("the edit would change more than the new {what}, so nothing was written");
    }
    Ok(text)
}

/// One past the last line of the `remote_mcp:` block that starts at `i`. A list may sit at the
/// key's own indent (`- name:` under `remote_mcp:` with no extra spaces).
fn list_block_end(lines: &[String], i: usize) -> usize {
    let mut end = i + 1;
    let mut j = i + 1;
    while j < lines.len() {
        let line = &lines[j];
        if is_blank_or_comment(line) {
            j += 1;
        } else if indent_of(line) > 0 || line.starts_with("- ") {
            j += 1;
            end = j;
        } else {
            break;
        }
    }
    end
}

/// `content` without the server called `name`, or why it cannot be done safely.
pub fn remove_server_text(content: &str, name: &str) -> Result<String> {
    remove_entry_text(content, "remote_mcp", "remote MCP server", name)
}

/// `content` without the entry called `name` in the top-level list `key`, or why it cannot be
/// done safely. The same re-parse check as [`add_entry_text`].
pub fn remove_entry_text(content: &str, key: &str, what: &str, name: &str) -> Result<String> {
    let before = parse(content)?;
    if !names_in(&before, key).iter().any(|n| n == name) {
        bail!("there is no {what} called `{name}`");
    }
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    let Some(list) = list_line(&lines, key) else {
        bail!("`{key}` is not written as a block in the config file; edit it there");
    };
    let end = list_block_end(&lines, list);
    let Some((start, dash)) = entry_start(&lines, list + 1, end, name) else {
        bail!(
            "`{name}` is not written as `- name: {name}` first in its entry in the config file; \
             edit it there"
        );
    };
    let stop = entry_end(&lines, start, dash, end);
    lines.drain(start..stop);
    let end = list_block_end(&lines, list);
    if (list + 1..end).all(|j| is_blank_or_comment(&lines[j])) {
        lines.drain(list + 1..end);
        lines[list] = format!("{key}: []");
    }
    let mut text = lines.join("\n");
    text.push('\n');
    let mut expected = before;
    if let Some(seq) = expected.get_mut(key).and_then(|v| v.as_sequence_mut()) {
        seq.retain(|e| e.get("name").and_then(|n| n.as_str()) != Some(name));
    }
    if parse(&text)? != expected {
        bail!("the edit would change more than the removed {what}, so nothing was written");
    }
    Ok(text)
}

/// The server a sign-in in the Lockbox belongs to. Owner paths only.
pub struct SignedInServer<'a> {
    pub name: &'a str,
    pub url: &'a str,
    /// The Lockbox item that opens it; none for a server that asks for nothing.
    pub item: Option<&'a str>,
    /// Whether HQ may also use it in turns the owner did not type.
    pub on_its_own: bool,
}

/// `content` with the server in, in place of the entry an earlier sign-in to it left. An entry the
/// owner wrote with a key of its own is never touched.
fn with_signed_in(content: &str, s: &SignedInServer<'_>) -> Result<String> {
    check_server_name(s.name)?;
    let there = entries_of(&parse(content)?, "remote_mcp")
        .into_iter()
        .find(|e| e.get("name").and_then(|n| n.as_str()) == Some(s.name));
    let text = match there {
        None => content.to_string(),
        Some(e) => {
            let get = |k: &str| e.get(k).and_then(|v| v.as_str()).map(str::to_string);
            let key = get("api_key");
            if get("url").as_deref() != Some(s.url)
                || key.is_some_and(|k| k != format!("lockbox:{}", s.name))
            {
                bail!(
                    "the settings already have a tool called {} with another address or a key of its own: choose another name",
                    s.name
                );
            }
            remove_server_text(content, s.name)?
        }
    };
    let mut entry = serde_yaml::Mapping::new();
    entry.insert("name".into(), s.name.into());
    entry.insert("url".into(), s.url.into());
    if let Some(item) = s.item {
        entry.insert("api_key".into(), format!("lockbox:{item}").into());
    }
    entry.insert("live_user_turn_only".into(), (!s.on_its_own).into());
    add_entry_text(&text, "remote_mcp", "remote MCP server", s.name, &entry)
}

/// Whether [`put_signed_in`] would go through, said before the owner is sent off to sign in.
pub fn check_signed_in(path: &Path, s: &SignedInServer<'_>) -> Result<()> {
    let (content, _held) = open_for_edit(path)?;
    with_signed_in(&content, s).map(drop)
}

pub fn put_signed_in(path: &Path, s: &SignedInServer<'_>) -> Result<()> {
    let (content, _held) = open_for_edit(path)?;
    commit(path, &with_signed_in(&content, s)?).map(drop)
}

/// Takes out the server that the Lockbox item `item` opened, when there is one.
pub fn drop_signed_in(path: &Path, item: &str) -> Result<()> {
    let (content, _held) = open_for_edit(path)?;
    let key = format!("lockbox:{item}");
    let ours = entries_of(&parse(&content)?, "remote_mcp").iter().any(|e| {
        let is = |k: &str, v: &str| e.get(k).and_then(|x| x.as_str()) == Some(v);
        is("name", item) && is("api_key", &key)
    });
    if ours {
        commit(path, &remove_server_text(&content, item)?)?;
    }
    Ok(())
}

pub struct RemoteMcpAddTool;

#[async_trait]
impl HqTool for RemoteMcpAddTool {
    fn name(&self) -> &str {
        MCP_ADD_TOOL
    }

    fn description(&self) -> &str {
        "Add a remote MCP server (an https URL) that needs no sign-in, so its tools show up as \
         `<name>_discover` and `<name>_call`. The owner approves the exact name and URL. One that \
         wants a sign-in (Notion, Linear, Todoist and most others) the owner connects themselves in \
         Settings, Lockbox, Connect a tool: tell them so. A URL that carries a credential is refused. \
         The server's tools stay off for turns the owner did not type."
    }

    fn search_hint(&self) -> Option<&str> {
        Some("connect or add an MCP server, add a remote tool server by URL")
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["name", "url"],
            "properties": {
                "name": {"type": "string", "description": "Lowercase letters, digits and underscores; becomes the tool prefix"},
                "url": {"type": "string", "description": "The server's https URL, with no key in it"}
            }
        })
    }

    fn category(&self) -> &str {
        "config"
    }

    async fn validate(&self, args: &Value) -> ValidationResult {
        ValidationResult::of(
            open_for_edit(&HqConfig::config_file_path())
                .and_then(|(text, _held)| added(&text, args)),
        )
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        run_add(&HqConfig::config_file_path(), &args)
    }
}

/// The server to add and the config file's text with it in.
fn added(content: &str, args: &Value) -> Result<(String, url::Url, String)> {
    let (name, url) = server_args(args)?;
    let text = add_server_text(content, &name, url.as_str())?;
    Ok((name, url, text))
}

fn run_add(path: &Path, args: &Value) -> Result<Value> {
    owner_attestation::require(args)?;
    let (content, _held) = open_for_edit(path)?;
    let (name, url, text) = added(&content, args)?;
    let done = commit(path, &text)?;
    Ok(json!({
        "success": true,
        "added": name,
        "url": url.as_str(),
        "backup": done.backup.map(|b| b.display().to_string()),
        "note": "It has no key and its tools are off for turns the owner did not type. If it wants a sign-in, the owner connects it in Settings, Lockbox instead. They should appear from your next message; no new chat is needed."
    }))
}

pub struct RemoteMcpRemoveTool;

#[async_trait]
impl HqTool for RemoteMcpRemoveTool {
    fn name(&self) -> &str {
        MCP_REMOVE_TOOL
    }

    fn description(&self) -> &str {
        "Remove a remote MCP server by name. The owner approves it. The server's entry, including \
         any key it held, leaves the config file; the backup of the old file still has it."
    }

    fn search_hint(&self) -> Option<&str> {
        Some("remove or disconnect an MCP server")
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["name"],
            "properties": {"name": {"type": "string"}}
        })
    }

    fn category(&self) -> &str {
        "config"
    }

    async fn validate(&self, args: &Value) -> ValidationResult {
        ValidationResult::of(
            open_for_edit(&HqConfig::config_file_path())
                .and_then(|(text, _held)| removed(&text, args)),
        )
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        run_remove(&HqConfig::config_file_path(), &args)
    }
}

/// The server to remove and the config file's text without it.
fn removed<'a>(content: &str, args: &'a Value) -> Result<(&'a str, String)> {
    let name = args.get("name").and_then(Value::as_str).unwrap_or_default();
    Ok((name, remove_server_text(content, name)?))
}

fn run_remove(path: &Path, args: &Value) -> Result<Value> {
    owner_attestation::require(args)?;
    let (content, _held) = open_for_edit(path)?;
    let (name, text) = removed(&content, args)?;
    let done = commit(path, &text)?;
    Ok(json!({
        "success": true,
        "removed": name,
        "backup": done.backup.map(|b| b.display().to_string()),
    }))
}

/// What a remote MCP call would do, for the owner's approval card.
pub fn describe_mcp(tool: &str, args: &Value) -> Option<String> {
    if tool == MCP_ADD_TOOL {
        let (name, url) = server_args(args).ok()?;
        return Some(format!(
            "If approved, it adds the remote MCP server `{name}` at {url}, with no key, its tools \
             off for turns you did not type. Only approve a server you trust: its tools can act \
             on whatever it is connected to."
        ));
    }
    if tool == MCP_REMOVE_TOOL {
        let name = args.get("name").and_then(Value::as_str)?;
        return Some(format!(
            "If approved, it removes the remote MCP server `{name}` from the config file, with \
             any key it held. The old file is kept as a backup."
        ));
    }
    None
}

/// Every tool in this module, for the chat's tool list.
pub fn create_config_edit_tools() -> Vec<Box<dyn HqTool>> {
    vec![
        Box::new(ConfigEditTool),
        Box::new(RemoteMcpAddTool),
        Box::new(RemoteMcpRemoveTool),
    ]
}

#[cfg(test)]
mod tests;
