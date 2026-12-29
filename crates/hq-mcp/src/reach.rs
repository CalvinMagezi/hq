//! What the owner's levels in the Lockbox change about the tools one caller has
//! (`hq_tools::lockbox::door::levels`). A profile is a fixed list of names. On top of it, an item the
//! owner lets a caller use brings its tools, and one they shut it out of takes them away. Nothing else of
//! the profile changes, and the rules that go by profile keep reading the list alone.

use hq_core::config::{HqConfig, agent_audience};
use hq_db::Database;
use hq_tool_api::connected::CALL_TOOL_SUFFIX;
use hq_tool_api::registry::ToolRegistry;
use hq_tools::connected_work;
use hq_tools::egress_gate::{self, Screen, Screened};
use hq_tools::lockbox::door::BY_LEVEL_ARG;
use hq_tools::lockbox::door::levels::{self, Level};
use hq_tools_web::remote_mcp;
use serde_json::{Value, json};

/// Built per request, for a caller the transport proved.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Reach {
    opened: Vec<String>,
    closed: Vec<String>,
    /// A connection also has the tools about its own requests for the owner's yes, whatever
    /// its profile.
    own_requests: bool,
}

impl Reach {
    /// For `actor`, whose profile is `allowed`.
    pub fn of(db: &Database, actor: &str, allowed: Option<&[&str]>) -> Self {
        let mut out = Self::default();
        let mut google = Vec::new();
        // Whoever may ask for the owner's keys may ask for this too.
        let may_ask = allowed.is_none_or(|a| a.contains(&hq_tools::lockbox::CALL_TOOL));
        for (item, level) in levels::of_caller(db, actor) {
            if item.google {
                google.push(level);
                continue;
            }
            if item.github {
                // Shut out of GitHub means every way HQ reads or writes it.
                match level {
                    Level::Given => out.opened.push(GITHUB_TOOLS[0].into()),
                    Level::Unsaid if may_ask => out.opened.push(GITHUB_TOOLS[0].into()),
                    Level::Unsaid => {}
                    Level::Off => out.closed.extend(GITHUB_TOOLS.map(String::from)),
                }
                continue;
            }
            if item.key && level == Level::Given {
                // The name of the item is what a call needs, and `lockbox` says it.
                out.opened.extend(KEY_TOOLS.map(String::from));
            }
            let tools = remote_mcp::tools_of(&item.name);
            match level {
                Level::Given => out.opened.extend(tools),
                Level::Unsaid if may_ask => out.opened.extend(tools),
                Level::Unsaid => {}
                Level::Off => out.closed.extend(tools),
            }
        }
        // Whoever may use a connected tool may read what was already done with it.
        if out.opened.iter().any(|t| t.ends_with(CALL_TOOL_SUFFIX)) {
            out.opened.push(connected_work::sent::TOOL.into());
        }
        if google.contains(&Level::Given) {
            out.opened.push(hq_tools::google::TOOL.into());
        } else if !google.is_empty() && google.iter().all(|l| *l == Level::Off) {
            out.closed.push(hq_tools::google::TOOL.into());
        }
        out
    }

    /// The same, for a connector grant.
    pub fn with_own_requests(mut self) -> Self {
        self.own_requests = true;
        self
    }

    /// Whether the caller has `tool`.
    pub fn has(&self, allowed: Option<&[&str]>, tool: &str) -> bool {
        !self.closed.iter().any(|t| t == tool)
            && (allowed.is_none_or(|a| a.contains(&tool))
                || self.opened.iter().any(|t| t == tool)
                || (self.own_requests && hq_tools::own_approvals::TOOLS.contains(&tool)))
    }

    /// Whether it has `tool` only because of a level the owner gave it.
    pub(crate) fn only_by_level(&self, allowed: Option<&[&str]>, tool: &str) -> bool {
        allowed.is_some_and(|a| !a.contains(&tool) && !a.contains(&hq_tools::lockbox::CALL_TOOL))
            && self.opened.iter().any(|t| t == tool)
    }

    /// `args` with what the gateway proves about the caller on them, for a check made before the call: a tool
    /// then says of the owner's accounts only what this caller may hear.
    pub fn marked(&self, allowed: Option<&[&str]>, actor: &str, tool: &str, args: &Value) -> Value {
        let mut args = args.clone();
        if let Some(obj) = args.as_object_mut() {
            obj.insert(hq_db::actors::ACTOR_ARG.into(), json!(actor));
            if self.only_by_level(allowed, tool) {
                obj.insert(BY_LEVEL_ARG.into(), json!(true));
            }
        }
        args
    }

    pub(crate) fn opens(&self) -> bool {
        !self.opened.is_empty()
    }

    /// Said to the caller when it connects, so it knows what the owner lets it use.
    pub fn words(&self) -> Option<String> {
        let mut names: Vec<&str> = self.opened.iter().map(String::as_str).collect();
        names.sort_unstable();
        names.dedup();
        let attach = if names.iter().any(|n| n.ends_with(CALL_TOOL_SUFFIX)) {
            " To attach a vault file, write {\"$hq_file\": \"<vault path>\"} where the tool wants the \
             file in base64. Other agents use these tools too: read `sent_log` before you send or \
             answer anything."
        } else {
            ""
        };
        (!names.is_empty()).then(|| {
            format!(
                "You may use the owner's own tools through HQ: {}. HQ signs in itself: never ask for a key or \
                 a password. A `_discover` tool lists what its `_call` tool takes. Run a `_call` that only \
                 looks through `hq_read`.{attach}",
                names.join(", ")
            )
        })
    }
}

const KEY_TOOLS: [&str; 2] = [hq_tools::lockbox::TOOL, hq_tools::lockbox::CALL_TOOL];
/// The tool that uses the GitHub connection, then the others that read or write GitHub.
const GITHUB_TOOLS: [&str; 4] = [
    hq_tools::github_user::api_tool::TOOL,
    "github_read",
    "github_clone",
    "github_write",
];

/// Whether this call to one of the owner's tools changes nothing, so that `hq_read` may run it. `false` for
/// every other tool: the trait `ReadOnly` says it there.
pub fn only_looks(registry: &ToolRegistry, tool: &str, args: &Value) -> bool {
    match tool {
        hq_tools::google::TOOL => hq_tools::google::only_looks(args),
        hq_tools::github_user::api_tool::TOOL => hq_tools::github_user::api_tool::only_looks(args),
        hq_tools::desk_terminal::TOOL => hq_tools::desk_terminal::only_looks(args),
        hq_tools::lockbox::TOOL => true,
        hq_tools::lockbox::CALL_TOOL => !hq_tools::lockbox::changes_something(args),
        _ => is_remote(registry, tool) && levels::is_look(remote_mcp::needs(tool, args)),
    }
}

pub fn is_remote(registry: &ToolRegistry, tool: &str) -> bool {
    registry
        .get(tool)
        .is_some_and(|t| t.category() == remote_mcp::REMOTE_MCP_CATEGORY)
}

/// Why this caller may not attach the vault files a connected call names (`$hq_file`). Naming a
/// file sends its bytes out, so it takes the same right as reading it by that path: `vault_read`
/// and the folder rules. Asked before the owner is, and before the file is read.
pub fn may_not_attach(
    reach: Option<&Reach>,
    allowed: Option<&[&str]>,
    actor: Option<&str>,
    client: Option<&str>,
    args: &Value,
) -> Option<String> {
    let named = match connected_work::files::refs(args.get("args")?) {
        Ok(named) if named.is_empty() => return None,
        Ok(named) => named,
        Err(e) => return Some(format!("{e}.")),
    };
    let may_read = match reach {
        Some(reach) => reach.has(allowed, READS_NOTES),
        None => allowed.is_none_or(|a| a.contains(&READS_NOTES)),
    };
    if !may_read {
        return Some("This key cannot read the vault, so it cannot attach a file from it.".into());
    }
    let rules = egress_gate::current_rules();
    let audience = agent_audience(actor, client);
    let vault = HqConfig::load_cached().ok().map(|c| c.vault_path.clone());
    let screen = Screen {
        rules: &rules,
        audience: &audience,
        vault_root: vault.as_deref(),
    };
    named.iter().find_map(|file| {
        // The rules go by where the file is, not only by how the call spells it.
        let led = vault
            .as_deref()
            .and_then(|v| connected_work::files::locate(v, &file.path).ok())
            .map(|(_, path)| path);
        [Some(file.path.clone()), led]
            .into_iter()
            .flatten()
            .find_map(|path| screen.refuse_args(&json!({ "path": path }), &mut Screened::default()))
    })
}

const READS_NOTES: &str = "vault_read";

/// What a call to one of the owner's tools is in the Lockbox's record, in the words the tool itself
/// writes when it runs.
fn record_words(tool: &str, args: &Value) -> String {
    let words = match tool {
        hq_tools::google::TOOL => hq_tools::google::record_words(args),
        hq_tools::github_user::api_tool::TOOL => {
            hq_tools::github_user::api_tool::record_words(args)
        }
        hq_tools::lockbox::CALL_TOOL => hq_tools::lockbox::record_words(args),
        _ => hq_tool_api::connected::record(tool, args),
    };
    words.unwrap_or_else(|| tool.to_string())
}

/// Writes in the Lockbox's record that the owner said no to the card for this call. Nothing for a call
/// that uses none of their sign-ins or keys.
pub fn note_declined(db: &Database, actor: &str, tool: &str, args: &Value) {
    let item =
        remote_mcp::item_of(tool).or_else(|| levels::wants(tool, args).map(|(item, _)| item));
    if let Some(item) = item {
        levels::note_declined(db, actor, &item, &record_words(tool, args));
    }
}

/// Why a call that would wait for the owner is refused without asking them: it goes further than the level
/// they set for this caller.
pub fn too_far(db: &Database, actor: &str, tool: &str, args: &Value) -> Option<String> {
    let (item, needs) = match remote_mcp::item_of(tool) {
        Some(item) => (item, remote_mcp::needs(tool, args)),
        None => levels::wants(tool, args)?,
    };
    let why = levels::refusal(db, actor, &item, needs)?;
    levels::note_too_far(db, actor, &item, &record_words(tool, args));
    Some(
        if remote_mcp::item_of(tool).is_some() && !remote_mcp::is_listed(tool) {
            format!(
                "{why} If the call only looks, list the server's tools first: HQ goes by what the server says of each."
            )
        } else {
            why
        },
    )
}
