//! Two-tool gateway: `hq_discover` browses the registry and `hq_call` invokes a
//! tool by name, so the MCP token footprint stays near 1K whatever the registry size.

use hq_core::microcompact::{
    MICROCOMPACT_THRESHOLD, MicrocompactStrategy, PAGE_BUDGET_BYTES, microcompact,
};
use hq_core::tokens::count_tokens_fast;
use hq_tool_api::registry::ToolRegistry;
use hq_tool_api::traits::{self, Trait};
use hq_tool_api::util::error_text;
use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock, Tool};
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::debug;

use crate::egress;
use crate::ledger;
use crate::reach::Reach;

/// Parameters for the `hq_discover` tool.
#[derive(Debug, Default, Deserialize)]
struct DiscoverArgs {
    category: Option<String>,
    query: Option<String>,
    /// Most tools to return. Defaults to 5 for a query and 25 for a category.
    limit: Option<usize>,
    /// Return the full description and parameter schema for each tool.
    #[serde(default)]
    detail: bool,
}

/// Most tools one compact `hq_discover` call returns, whatever `limit` says.
const MAX_COMPACT: usize = 50;
/// Most tools one `detail: true` call returns: full schemas are the expensive form.
const MAX_DETAIL: usize = 10;
const DEFAULT_QUERY_LIMIT: usize = 5;
const DEFAULT_CATEGORY_LIMIT: usize = 25;

/// Parameters for the `hq_call` tool.
#[derive(Debug, Deserialize)]
struct CallArgs {
    tool: String,
    args: Option<Value>,
}

/// Tool names reachable by a Spark-scoped connection: read and status only.
/// No writes, deletes, publish, dispatch, or agent-to-agent messaging tools
/// are included. See
/// the Spark integration design notes.
pub fn spark_readonly_allowlist() -> &'static [&'static str] {
    traits::names(Trait::KeyRead)
}

/// Tools whose results the door cannot fully screen afterwards: a packet renders note text into
/// prose, and the change list names notes that are gone. Each is told someone outside is asking.
const TOLD_OUTSIDE: &[&str] = &[
    "brief",
    "brief_check",
    "context_packet",
    "vault_changes",
    "vault_state",
];

/// Polled every few seconds by a screen: its calls are not recorded, and its reply stays
/// compact JSON, since a cut reply cannot be parsed.
const PRESENCE_TOOL: &str = "hq_presence";

/// The gateway tool that runs any tool the key reaches. The original name, kept working.
pub const CALL_TOOL: &str = "hq_call";
/// Runs a tool that changes nothing, and is listed with `readOnlyHint`.
pub const READ_TOOL: &str = "hq_read";
/// Runs any tool the key reaches, and is listed as a tool that may change things.
pub const WRITE_TOOL: &str = "hq_write";

/// Whether `name` is one of the three gateway tools that run a registry tool.
pub fn runs_a_tool(name: &str) -> bool {
    matches!(name, CALL_TOOL | READ_TOOL | WRITE_TOOL)
}

/// Everything the presence key (`AGENTHQ_PRESENCE_API_KEY`) opens.
pub fn presence_allowlist() -> &'static [&'static str] {
    traits::names(Trait::KeyPresence)
}

/// Tool names reachable by a handoff-scoped connection (`AGENTHQ_HANDOFF_API_KEY`):
/// the read tools plus filing and updating tasks and starting coding-agent
/// sessions. Starting a claude-code session runs it with permissions skipped,
/// so this key is code-execution equivalent on every configured host; bound it
/// with `agent_host.handoff_cwd_allow`. It cannot send to or read the output of a
/// session (`harness_session_send`, `harness_session_logs`, `harness_session_events`): the registry does
/// not record who created a session, so those would reach sessions this key
/// never started. No deletes, no vault writes, no session
/// stop/resume/link/goal changes, no config, no tools that reach other
/// services. It can ask HQ's chat agent a question (`hq_ask`) but only in
/// read-only mode, read back only the asks it made, and continue only threads those asks
/// started. The reply it gets is built without the session-log, the host and file-reading tools (see
/// `hq_tools::ask::HANDOFF_ASK_DENIED_PREFIXES`). An exact opt-in: a tool added to the registry later is denied until its row in
/// `hq_tool_api::traits` carries the key's trait.
pub fn handoff_allowlist() -> &'static [&'static str] {
    traits::names(Trait::KeyHandoff)
}

/// Tool names reachable by a tasks-scoped connection (`AGENTHQ_TASKS_API_KEY`, or
/// `hq mcp-serve --scope tasks`): reading, filing, updating and commenting on tasks, working
/// them under a lease (claim, next, heartbeat, release), filing or moving many at once, reading
/// their links and time, and creating the folders and initiatives to place them in. It has no vault tools, so a
/// client on a machine HQ's owner does not control never sees their notes, and none that
/// start, read or message a session, ask HQ's chat agent, delete anything or reach another
/// service, so unlike the handoff scope it is not code execution on any host. The task tools
/// also know the call came in on this scope (see `mark_scope`) and then set no routing tags,
/// write to no agent's mailbox, and attribute writes to `mcp:tasks`. An exact opt-in: a tool
/// added to the registry later is denied until its row in `hq_tool_api::traits` says so.
pub fn tasks_allowlist() -> &'static [&'static str] {
    traits::names(Trait::KeyTasks)
}

/// Tool names reachable by a notes-scoped connection (`AGENTHQ_NOTES_API_KEY`, or a connector
/// grant of scope `notes`): everything the read profile reaches ([`spark_readonly_allowlist()`]),
/// plus creating and editing notes and working tasks (everything in [`tasks_allowlist()`]). This
/// is the profile for a cloud session that reads the vault, writes down what it found and keeps
/// its tasks, and nothing else.
///
/// What it has no tool for stays with the full key: deleting, moving or importing notes, pinning,
/// recording who a person is (`vault_person_record_fact`), deciding a note's review state
/// (`note_review`), identity, running code or reading files outside the vault (shell, `file_edit_batch`,
/// git), settings (`config_edit`), updating HQ (`self_update_*`), starting or messaging sessions and
/// agents (`harness_session_*`, `agent_delegate`, `session_message_send`, `hq_ask`) and every
/// tool that sends something to a person or an outside account. A note tool cannot write into a
/// folder HQ loads as instructions or keeps private (see [`touches_system_folder`]) on this key: on
/// a connector grant the same write waits for the owner's approval instead. An exact list, so a
/// tool added to the registry later is denied until someone adds it here.
pub fn notes_allowlist() -> &'static [&'static str] {
    traits::names(Trait::KeyNotes)
}

/// Tool names reachable by an agent's own key at profile `agent` (an `hqp_` key made with
/// `hq principal add --profile agent`): the notes profile without the tools that only make noise
/// for an outside agent (session logs and events, a search of HQ's own chat history, restoring
/// an old chat), and with the reads it needs to work among others: why a task changed
/// (`task_history`, `task_activity`), where a note came from (`note_provenance`), linking its
/// notes to its task (`task_link_add`) and many notes in one call (`vault_batch_read`). It is held to
/// the notes rules everywhere ([`is_notes_like`]): no writes into HQ's own folders, task work
/// attributed to the caller, no routing. An exact list, so a new tool is denied until its row in
/// `hq_tool_api::traits` says so.
pub fn agent_allowlist() -> &'static [&'static str] {
    traits::names(Trait::KeyAgent)
}

/// Whether `allowed` is a profile held to the notes rules: the notes key or the agent profile.
pub fn is_notes_like(allowed: Option<&[&str]>) -> bool {
    allowed.is_some_and(|a| a == notes_allowlist() || a == agent_allowlist())
}

/// What a launched agent may call with its own session token: its team's task
/// threads, roster and sessions, and nothing that reads the wider vault or changes
/// settings.
/// An exact opt-in: a tool added later is denied until its row in `hq_tool_api::traits` says so.
pub fn session_allowlist() -> &'static [&'static str] {
    traits::names(Trait::KeySession)
}

/// What an agent the owner runs by hand in a desktop pane may call with the session secret HQ gave
/// its pane: look at the roster and at its space. Nothing that starts, messages, writes or
/// reads the vault: that agent is the owner's own shell, not a helper HQ launched and bounded.
pub fn desktop_session_allowlist() -> &'static [&'static str] {
    traits::names(Trait::KeyDesktopSession)
}

/// What a paired computer's own key reaches until the owner gives that computer full access:
/// sending text to the owner's devices (`hq send`). Nothing it can read with, start anything with
/// or change HQ with.
pub fn limited_device_allowlist() -> &'static [&'static str] {
    &[hq_tools::send_to_devices::TOOL]
}

/// Build the two MCP `Tool` definitions for the gateway.
///
/// Accepts the registry so the discover tool description includes the real category list.
pub fn create_gateway_tools(registry: &ToolRegistry) -> Vec<Tool> {
    create_gateway_tools_scoped(registry, None)
}

/// Like [`create_gateway_tools`], but a scoped caller (`allowed` is `Some`) is
/// told only about the categories that hold a tool it may use, so the tool
/// description does not enumerate the rest of the catalog.
pub fn create_gateway_tools_scoped(registry: &ToolRegistry, allowed: Option<&[&str]>) -> Vec<Tool> {
    create_gateway_tools_for(registry, allowed, &Reach::default())
}

/// [`create_gateway_tools_scoped`] for a caller whose levels in the Lockbox add to its profile or take
/// from it.
pub fn create_gateway_tools_for(
    registry: &ToolRegistry,
    allowed: Option<&[&str]>,
    reach: &Reach,
) -> Vec<Tool> {
    let categories = match allowed {
        None if *reach == Reach::default() => registry.categories(),
        _ => {
            let mut cats: Vec<String> = registry
                .discover(None, None)
                .into_iter()
                .filter(|t| reach.has(allowed, &t.name))
                .map(|t| t.category)
                .collect();
            cats.sort();
            cats.dedup();
            cats
        }
    }
    .join(", ");

    let discover_schema = json!({
        "type": "object",
        "properties": {
            "category": {
                "type": "string",
                "description": format!("Filter by category: {categories}")
            },
            "query": {
                "type": "string",
                "description": "What you want to do, in your own words. Results are ranked best first."
            },
            "limit": {
                "type": "integer",
                "description": "Most tools to return (default 5 for a query, 25 for a category)"
            },
            "detail": {
                "type": "boolean",
                "description": "Return full descriptions and parameter schemas instead of the compact call shape"
            }
        },
        "required": []
    });

    let call_schema = json!({
        "type": "object",
        "properties": {
            "tool": {
                "type": "string",
                "description": "Name of the tool to call (from hq_discover results)"
            },
            "args": {
                "type": "object",
                "description": "Arguments to pass to the tool (see tool's parameter schema)"
            }
        },
        "required": ["tool"]
    });
    // Only a call that can wait for the owner takes a reason.
    let mut write_schema = call_schema.clone();
    write_schema["properties"]["why"] = json!({
        "type": "string",
        "description": "If the owner may have to approve this: why you are asking, in one sentence. They see it as your words."
    });

    use rmcp::model::ToolAnnotations;
    let mut tools = vec![
        Tool::new(
            "hq_discover",
            "Discover available Agent-HQ tools. With no arguments, returns an index of every tool by category with a one-line summary. With category and/or query, returns the best matches ranked, each with its call shape (* required, ? optional); pass detail true or a tool's exact name for the full parameter schema.",
            rmcp::model::object(discover_schema),
        )
        .annotate(
            ToolAnnotations::new()
                .read_only(true)
                .destructive(false)
                .idempotent(true)
                .open_world(false),
        ),
        Tool::new(
            READ_TOOL,
            "Run an Agent-HQ tool that only reads (search, read, list, status). Refuses any tool that could change something: use hq_write for those. Find tools and their parameters with hq_discover.",
            rmcp::model::object(call_schema.clone()),
        )
        .annotate(
            ToolAnnotations::new()
                .read_only(true)
                .destructive(false)
                .idempotent(true)
                .open_world(false),
        ),
    ];
    // A key that reaches only read tools has nothing to write with.
    let reads_only = !reach.opens()
        && allowed.is_some_and(|a| a.iter().all(|t| traits::has(t, Trait::ReadOnly)));
    if !reads_only {
        tools.push(
            Tool::new(
                WRITE_TOOL,
                "Run any Agent-HQ tool you may use, including ones that create, change or send things. Use hq_read for tools that only read. Find tools and their parameters with hq_discover.",
                rmcp::model::object(write_schema.clone()),
            )
            .annotate(
                ToolAnnotations::new()
                    .read_only(false)
                    .destructive(true)
                    .idempotent(false)
                    .open_world(true),
            ),
        );
    }
    tools.push(Tool::new(
        CALL_TOOL,
        "Call any Agent-HQ tool by name with arguments (the same as hq_write, for older clients). Use hq_discover first to find available tools and their parameter schemas.",
        rmcp::model::object(write_schema),
    ));
    if crate::show::available(registry, allowed, reach) {
        tools.push(crate::show::tool());
    }
    tools
}

/// Count one tool-finding event in the local routing table. Best effort, like the usage log: a
/// failure here never fails a call. It stores a kind and a tool name, never the search words.
fn note_routing(db: &hq_db::Database, kind: &str, tool: &str) {
    let session_id = format!("mcp-{}", std::process::id());
    let _ = db.with_conn(|conn| {
        if let Err(e) = hq_db::tool_routing::record(conn, &session_id, kind, tool) {
            debug!(error = %e, "gateway: failed to record a tool routing event");
        }
        Ok(())
    });
}

/// Handle the `hq_discover` tool call, without counting it. The dispatcher uses [`run_discover`]
/// so it can count; the tests call this one.
#[cfg(test)]
pub(crate) fn handle_discover(
    registry: &ToolRegistry,
    arguments: Option<&serde_json::Map<String, Value>>,
    allowed: Option<&[&str]>,
) -> Result<CallToolResult, ErrorData> {
    run_discover(registry, arguments, allowed, &Reach::default()).map(|(result, _)| result)
}

/// [`handle_discover`], also saying how many tools matched a query (`None` for a call with no
/// query), so the caller can count a search that found something and one that found nothing.
fn run_discover(
    registry: &ToolRegistry,
    arguments: Option<&serde_json::Map<String, Value>>,
    allowed: Option<&[&str]>,
    reach: &Reach,
) -> Result<(CallToolResult, Option<usize>), ErrorData> {
    let args: DiscoverArgs = match arguments {
        Some(obj) => serde_json::from_value(Value::Object(obj.clone()))
            .map_err(|e| ErrorData::invalid_params(format!("invalid discover args: {e}"), None))?,
        None => DiscoverArgs::default(),
    };

    let mut results = registry.discover(args.category.as_deref(), args.query.as_deref());
    results.retain(|r| reach.has(allowed, &r.name));

    // The whole catalog with schemas runs past 100k characters, more than a client
    // wants by default; a bare call gets the index and narrows from there.
    let body = if args.category.is_none() && args.query.is_none() {
        discover_index(&results)
    } else {
        discover_matches(&results, &args)
    };
    let json_str = serde_json::to_string(&body).unwrap_or_else(|_| "[]".to_string());

    let matched = args.query.is_some().then_some(results.len());
    Ok((
        CallToolResult::success(vec![ContentBlock::text(json_str)]),
        matched,
    ))
}

/// The matches for a category or query. Compact by default: the call shape and a one-line
/// summary, about a tenth of the full schema. `detail: true` (or a query that is exactly one
/// tool's name) returns the full description and parameter schema instead. A cut list says how
/// many more there were, so the model can narrow the query rather than guess.
fn discover_matches(results: &[hq_tool_api::registry::ToolSummary], args: &DiscoverArgs) -> Value {
    let exact = args.query.as_deref().is_some_and(|q| {
        results
            .first()
            .is_some_and(|t| t.name.eq_ignore_ascii_case(q.trim()))
    });
    let full = args.detail || exact;
    let default = if args.query.is_some() {
        DEFAULT_QUERY_LIMIT
    } else {
        DEFAULT_CATEGORY_LIMIT
    };
    let ceiling = if full { MAX_DETAIL } else { MAX_COMPACT };
    // An exact name is one tool, whatever the limit says.
    let limit = if exact {
        1
    } else {
        args.limit.unwrap_or(default).clamp(1, ceiling)
    };
    let shown = &results[..results.len().min(limit)];
    let tools: Vec<Value> = shown
        .iter()
        .map(|t| {
            if full {
                serde_json::to_value(t).unwrap_or(Value::Null)
            } else {
                json!({
                    "name": t.name,
                    "category": t.category,
                    "call": t.signature(),
                    "summary": index_summary(t),
                })
            }
        })
        .collect();
    let mut out = json!({ "tools": tools });
    let more = results.len() - shown.len();
    if more > 0 {
        out["more"] = json!(more);
        out["next"] = json!(
            "More tools match. Narrow the query, raise limit, or call one tool by name with detail true for its full schema."
        );
    } else if !full && !shown.is_empty() {
        out["next"] = json!(
            "Call hq_discover with a tool's exact name for its full schema, or hq_call it using the call shape (* required, ? optional)."
        );
    }
    out
}

/// Longest one-line summary the index gives a tool.
const INDEX_SUMMARY_CHARS: usize = 100;

/// The categories and how many tools each holds, nothing else: the whole catalog is about 190
/// tools, which as an index ran to 20 KB or more on every bare call. `hq_discover(category)`
/// lists a category's tools.
fn discover_index(results: &[hq_tool_api::registry::ToolSummary]) -> Value {
    let mut categories: std::collections::BTreeMap<&str, usize> = Default::default();
    for t in results {
        *categories.entry(t.category.as_str()).or_default() += 1;
    }
    json!({
        "next": "Call hq_discover with a category (its tools) or a query (best matches), then hq_call a tool by name. A tool's exact name gives its schema and usage notes.",
        "tool_count": results.len(),
        "categories": categories,
    })
}

fn index_summary(t: &hq_tool_api::registry::ToolSummary) -> String {
    let text = t.search_hint.as_deref().unwrap_or(&t.description);
    let first = text
        .split(". ")
        .next()
        .unwrap_or(text)
        .trim_end_matches('.');
    match first.char_indices().nth(INDEX_SUMMARY_CHARS) {
        Some((cut, _)) => format!("{}...", &first[..cut]),
        None => first.to_string(),
    }
}

/// Instructions a scoped connection gets instead of the catalog: the catalog
/// would list tools the key cannot call.
pub const SCOPED_INSTRUCTIONS: &str = "Agent-HQ (restricted access). \
`hq_discover(category?, query?)` lists the tools this connection may use and \
`hq_call(tool, args)` runs one. Tools outside that list are refused.";

/// How any agent works a task, in the text every MCP client receives on connect. Short on
/// purpose; the installable `hq-tasks` skill has the long version.
const TASK_PROTOCOL_STEPS: &str = "## Working on tasks\n\
     HQ tracks your work as tasks. Your own queue: `task_next` picks the most urgent task assigned to you and starts it (or `task_list` with `assignee`, then `task_claim`).\n\
     1. Claim before you work. `task_claim` and `task_next` return a `lease` token: keep it for the session.\n\
     2. Pass `lease` on `task_update`, `task_comment_add` and `task_create` so the work is recorded as yours.\n\
     3. Call `task_heartbeat` every few minutes, with a `checkpoint` (summary, next_step) at good stopping points, so another session can pick up where you stopped.\n\
     4. Stop with `task_release` and a status: `ready_for_review` when done and it needs checking, `blocked` (the summary is the reason) when stuck, `to_do` to hand it back. Never `complete` unless the work is verified.\n";
const TASK_PROTOCOL_LINKS: &str = "5. Link what a task came from with `task_link_add`. File a big piece of work as its own initiative with one task per workstream.\n\
     Knowledge and notes belong in the vault, not in tasks.\n\n";
/// Agents coordinate through what others left behind, so a newcomer is told where to look.
const LOOK_FIRST: &str = "Before unassigned work: `work_board` shows who holds what, `trail_marks` what \
     other agents ran into in a repository.\n\n";
/// Tools that change many tasks or notes in one call. Each gets a batch id (when the caller sent
/// none).
const BATCH_TOOLS: [&str; 3] = ["task_create_many", "task_update_many", "vault_bulk"];

/// The tasks scope has no link-writing tool and no vault, so its step 5 names what it can do.
const TASK_PROTOCOL_LINKS_SCOPED: &str = "5. Give `task_create` the `links` a task came from (a url, pull request, commit or task). `task_create_many` files a big piece of work in one call.\n\n";

/// What a tasks-scoped connection is told on connect: the restricted-access note and how to
/// work a task with the tools it has.
pub fn tasks_scope_instructions() -> String {
    format!("{SCOPED_INSTRUCTIONS}\n\n{TASK_PROTOCOL_STEPS}{TASK_PROTOCOL_LINKS_SCOPED}")
}

/// What a read-only connection is told on connect. A client may keep only the first 512
/// characters, so where to start comes first.
pub fn read_scope_instructions() -> String {
    let first = if spark_readonly_allowlist().contains(&"brief") {
        "brief"
    } else {
        "find"
    };
    format!(
        "Start with `{first}`. Then `vault_changes`. Read sections, not whole notes.\n\n{SCOPED_INSTRUCTIONS}\n\nThis connection only reads."
    )
}

/// What a notes-scoped connection is told on connect: the restricted-access note, the notes it
/// may write and how to work a task with the tools it has.
pub fn notes_scope_instructions() -> String {
    format!(
        "{SCOPED_INSTRUCTIONS}\n\nThis connection reads the vault and may write notes: `vault_note` for a new note, \
         `vault_append_note` or `vault_patch_section` to add to an existing one. It cannot delete, move or import notes, \
         and it cannot write into HQ's own folders. To look something up, start with `find`.\n\n{TASK_PROTOCOL_STEPS}{TASK_PROTOCOL_LINKS_SCOPED}"
    )
}

/// What a launched session's connection is told on connect. Without it the helper gets no
/// instructions at all and reaches for tools its token does not open.
pub fn session_scope_instructions() -> String {
    format!(
        "{SCOPED_INSTRUCTIONS}\n\n{}",
        hq_tools::harness_session::HELPER_GUIDE
    )
}

/// Server instructions sent on `initialize`: how to use the two gateway tools, the task
/// protocol and the category names with counts. Under 2 KB, so a client does not cut it.
pub fn server_instructions(registry: &ToolRegistry) -> String {
    let mut instructions = String::with_capacity(2048);
    instructions.push_str(&format!(
        "Agent-HQ: {} tools behind a small gateway.\n\
         - `hq_call(tool, args)` runs a tool by name.\n\
         - `hq_discover(category?, query?)` lists categories; a category or query lists tools; a tool's exact name gives its schema and usage notes.\n\n",
        registry.len(),
    ));
    if registry.get(hq_tools::run_steps::TOOL).is_some() {
        instructions.push_str(
            "The owner approves some calls on their phone. When you know your next few calls, send them as one `run_steps` call: one approval.\n\n",
        );
    }
    if registry.get("find").is_some() {
        instructions.push_str(if registry.get("brief").is_some() {
            "Start with `brief` on a subject, `find` for one thing.\n\n"
        } else {
            "To look something up, start with `find`.\n\n"
        });
    }
    let core = [
        "vault_search",
        "vault_read",
        "vault_note",
        "web_search",
        "web_fetch",
        "harness_session_status",
        "harness_session_spawn",
    ];
    if core.iter().all(|name| registry.get(name).is_some()) {
        instructions.push_str(
            "Use `hq_read` for read-only tools such as `vault_search`, `vault_read` and `harness_session_status`. Use `hq_write` for the rest, such as `vault_note`, `web_search`, `web_fetch` and `harness_session_spawn`.\n\n",
        );
    }
    if registry.get("task_claim").is_some() {
        instructions.push_str(TASK_PROTOCOL_STEPS);
        instructions.push_str(TASK_PROTOCOL_LINKS);
    }
    if registry.get("work_board").is_some() && registry.get("trail_marks").is_some() {
        instructions.push_str(LOOK_FIRST);
    }
    // Names and counts only. The full catalog (about 24 KB here) was cut by clients after a few
    // categories, so what mattered was never seen; the lists sit behind `hq_discover(category)`.
    instructions.push_str("Categories: ");
    let line: Vec<String> = registry
        .category_counts()
        .into_iter()
        .map(|(name, count)| format!("{name} {count}"))
        .collect();
    instructions.push_str(&line.join(", "));
    instructions.push('\n');
    instructions
}

/// Route a gateway `tools/call` by name; the stdio server and the HTTP transport
/// both call this so the two cannot drift.
pub async fn dispatch(
    registry: &ToolRegistry,
    name: &str,
    arguments: Option<&serde_json::Map<String, Value>>,
    db: &hq_db::Database,
    allowed: Option<&[&str]>,
) -> Result<CallToolResult, ErrorData> {
    dispatch_as(registry, name, arguments, db, allowed, None, None, None).await
}

/// Like `dispatch`, for a caller that proved it is the launched session
/// `caller_session`, a claude.ai connector grant labelled `connector`, or the agent `principal`
/// (an id from `hq_db::principals`, proved by its own key). Tools see those and nothing a caller
/// wrote in their place.
#[allow(clippy::too_many_arguments)]
pub async fn dispatch_as(
    registry: &ToolRegistry,
    name: &str,
    arguments: Option<&serde_json::Map<String, Value>>,
    db: &hq_db::Database,
    allowed: Option<&[&str]>,
    caller_session: Option<&str>,
    connector: Option<&str>,
    principal: Option<&str>,
) -> Result<CallToolResult, ErrorData> {
    let caller = Caller {
        session: caller_session,
        connector,
        principal,
        ..Default::default()
    };
    dispatch_for(registry, name, arguments, db, allowed, caller).await
}

/// [`dispatch_as`] with everything the transport proved about the caller in one value, the actor
/// id included (`hq_db::actors`).
pub async fn dispatch_for(
    registry: &ToolRegistry,
    name: &str,
    arguments: Option<&serde_json::Map<String, Value>>,
    db: &hq_db::Database,
    allowed: Option<&[&str]>,
    caller: Caller<'_>,
) -> Result<CallToolResult, ErrorData> {
    let none = Reach::default();
    let reach = caller.reach.unwrap_or(&none);
    let result = match name {
        "hq_discover" => {
            run_discover(registry, arguments, allowed, reach).map(|(result, matched)| {
                if let Some(n) = matched {
                    note_routing(
                        db,
                        if n > 0 {
                            hq_db::tool_routing::SEARCH_HIT
                        } else {
                            hq_db::tool_routing::SEARCH_MISS
                        },
                        "",
                    );
                }
                result
            })
        }
        // `hq_call` is the first form and stays for every client and prompt written for it. The
        // other two are the same call with a name a client can tell apart: `hq_read` carries
        // `readOnlyHint` (a client that honours it runs it without asking) and refuses any tool
        // that is not read-only, so the hint is a promise the server keeps.
        CALL_TOOL | WRITE_TOOL => match batch_args(registry, arguments, allowed) {
            Some(steps) => crate::run_steps::run(registry, &steps, db, allowed, caller).await,
            None => handle_call_as(registry, arguments, db, allowed, caller).await,
        },
        READ_TOOL => {
            let caller = Caller {
                read_only: true,
                ..caller
            };
            handle_call_as(registry, arguments, db, allowed, caller).await
        }
        crate::show::SHOW_TOOL => {
            let args = crate::show::call_args(arguments);
            let caller = Caller {
                show: true,
                ..caller
            };
            handle_call_as(registry, Some(&args), db, allowed, caller).await
        }
        other => Err(ErrorData::invalid_params(
            format!("unknown tool: {other}. Use hq_discover, hq_read or hq_write."),
            None,
        )),
    };
    result.map(without_result_type)
}

/// The arguments of an `hq_call` to `run_steps`, when this caller has that tool. Anything else,
/// a scoped key included, goes the ordinary way and is answered there.
fn batch_args(
    registry: &ToolRegistry,
    arguments: Option<&serde_json::Map<String, Value>>,
    allowed: Option<&[&str]>,
) -> Option<Value> {
    let tool = hq_tools::run_steps::TOOL;
    let call = arguments?;
    (call.get("tool").and_then(Value::as_str) == Some(tool)
        && registry.get(tool).is_some()
        && allowed.is_none_or(|a| a.contains(&tool)))
    .then(|| call.get("args").cloned().unwrap_or_else(|| json!({})))
}

/// `resultType` is a 2026-07-28 field; hq-web serializes this result as-is for 2024-11-05 clients.
fn without_result_type(mut result: CallToolResult) -> CallToolResult {
    result.result_type = None;
    result
}

/// Handle the `hq_call` tool call for a caller with no attested session.
#[cfg(test)]
pub(crate) async fn handle_call(
    registry: &ToolRegistry,
    arguments: Option<&serde_json::Map<String, Value>>,
    db: &hq_db::Database,
    allowed: Option<&[&str]>,
) -> Result<CallToolResult, ErrorData> {
    handle_call_as(registry, arguments, db, allowed, Caller::default()).await
}

/// Who the transport proved is calling, beyond the key's allowlist.
#[derive(Default, Clone, Copy)]
pub struct Caller<'a> {
    pub session: Option<&'a str>,
    pub connector: Option<&'a str>,
    /// An agent with a key of its own. Its calls are marked like a connector's, so the tools name
    /// it as the author, but it has no owner approval behind it, so it is held to the notes-key
    /// rules (no writes into HQ's own folders).
    pub principal: Option<&'a str>,
    /// The caller as one `hq_db::actors` id, whichever way it came in. Logged on every call and
    /// passed to tools as `_hq_actor`. `None` for a transport that does not say (stdio).
    pub actor: Option<&'a str>,
    /// What the call said about itself in `_meta`: agent session, client, trace id.
    pub origin: Option<&'a hq_db::actors::Origin>,
    /// The name the client gave when it connected (stdio, which sends no `origin`). Read only by
    /// the folder rules.
    pub client_name: Option<&'a str>,
    /// What the owner's levels in the Lockbox change about the tools it has.
    pub reach: Option<&'a Reach>,
    /// The call came in through `hq_read`: only tools that change nothing run (see
    /// [`Trait::ReadOnly`]). Set by [`dispatch_for`], never by a transport.
    pub read_only: bool,
    /// The call came in as `hq_show`: the answer carries the model for a turning view. Set by
    /// [`dispatch_for`], never by a transport.
    pub show: bool,
}

/// What a call with no actor is logged as: the stdio server and old callers.
const UNKNOWN_ACTOR: &str = "mcp-external";

pub(crate) async fn handle_call_as(
    registry: &ToolRegistry,
    arguments: Option<&serde_json::Map<String, Value>>,
    db: &hq_db::Database,
    allowed: Option<&[&str]>,
    caller: Caller<'_>,
) -> Result<CallToolResult, ErrorData> {
    let session_id = format!("mcp-{}", std::process::id());

    let Some(obj) = arguments else {
        return Err(ErrorData::invalid_params(
            "hq_call requires arguments",
            None,
        ));
    };
    let mut args: CallArgs = serde_json::from_value(Value::Object(obj.clone()))
        .map_err(|e| ErrorData::invalid_params(format!("invalid call args: {e}"), None))?;
    // An old name becomes the current one before any list is checked, so every allowlist and
    // approval rule sees one name per tool. Aliases are not registered, so no catalogue shows them.
    let alias = hq_tool_api::aliases::alias_for(&args.tool);
    if let Some(alias) = alias {
        args.tool = alias.new.to_string();
    } else if let Some(why) = hq_tool_api::aliases::retired_reason(&args.tool) {
        return Err(ErrorData::invalid_params(
            format!("{} is retired: {why}.", args.tool),
            None,
        ));
    }

    // A tool outside the key's scope is answered exactly like one that does not exist, so a
    // scoped key cannot learn which tools HQ has beyond its own list by probing names.
    let in_scope = match caller.reach {
        Some(reach) => reach.has(allowed, &args.tool),
        None => allowed.is_none_or(|allowed| allowed.contains(&args.tool.as_str())),
    };
    let tool = registry
        .get(&args.tool)
        .filter(|_| in_scope)
        .ok_or_else(|| {
            let suggestion = registry.did_you_mean(&args.tool, allowed);
            note_routing(
                db,
                if suggestion.is_empty() {
                    hq_db::tool_routing::UNKNOWN_TOOL
                } else {
                    hq_db::tool_routing::UNKNOWN_TOOL_HELPED
                },
                &args.tool,
            );
            ErrorData::invalid_params(format!("unknown tool: {}.{suggestion}", args.tool), None)
        })?;
    if caller.read_only
        && !traits::has(&args.tool, Trait::ReadOnly)
        && !crate::reach::only_looks(
            registry,
            &args.tool,
            args.args.as_ref().unwrap_or(&Value::Null),
        )
    {
        return Err(ErrorData::invalid_params(
            format!(
                "{} can change things, so it does not run through hq_read. Call it through hq_write.",
                args.tool
            ),
            None,
        ));
    }

    if let Some(why) = crate::call_shape::problem(obj) {
        return Err(ErrorData::invalid_params(
            format!("{}: {why}", args.tool),
            None,
        ));
    }

    let mut call_args = args.args.unwrap_or(json!({}));
    if call_args.is_null() {
        call_args = json!({});
    }
    if let Some(alias) = alias {
        hq_tool_api::aliases::apply_preset(alias, &mut call_args);
    }
    if traits::has(&args.tool, Trait::MarkedDenied)
        && hq_tools::harness_session::spawned_session(&call_args).is_some()
    {
        return Err(ErrorData::invalid_params(
            format!(
                "{}: {}",
                args.tool,
                hq_tools::harness_session::SPAWNED_REFUSAL
            ),
            None,
        ));
    }
    // A connector grant reaches here only after the owner approved a write into a system folder.
    // A notes key has no owner to ask, so the folders HQ loads as instructions or keeps private
    // are closed to it.
    if is_notes_like(allowed)
        && caller.connector.is_none()
        && touches_system_folder(&args.tool, &call_args)
    {
        return Err(ErrorData::invalid_params(
            format!(
                "{}: this key cannot write into HQ's own folders (skills, commands, agents, system)",
                args.tool
            ),
            None,
        ));
    }
    // The agent profile, on a key or a connector grant, reads the owner's people, money and
    // family folders and does not write them.
    if allowed == Some(agent_allowlist()) && touches_owner_only_folder(&args.tool, &call_args) {
        return Err(ErrorData::invalid_params(
            format!(
                "{}: the agent profile can read the owner's People, Finances and Family folders but not write them. Put what you found in a note elsewhere and say so on your task.",
                args.tool
            ),
            None,
        ));
    }
    mark_scope(
        &mut call_args,
        allowed,
        caller.connector.or(caller.principal),
    );
    attest_caller(&mut call_args, caller.session);
    attest_actor(&mut call_args, caller.actor, caller.origin);
    // After the caller's own `_hq_` keys were taken out.
    if caller.show
        && let Some(obj) = call_args.as_object_mut()
    {
        obj.insert(crate::show::VIEW_KEY.into(), json!(true));
    }
    if caller
        .reach
        .is_some_and(|r| r.only_by_level(allowed, &args.tool))
        && let Some(obj) = call_args.as_object_mut()
    {
        obj.insert(hq_tools::lockbox::door::BY_LEVEL_ARG.into(), json!(true));
    }
    // Every call has a trace id: the caller's own when it sent a `traceparent`, else a fresh one.
    // The gateway's ledger row and the rows a tool writes itself (field changes) share it.
    let trace_id = caller
        .origin
        .and_then(|o| o.trace_id.clone())
        .unwrap_or_else(hq_db::ledger::new_trace_id);
    // Only a transport that sends an origin (the HTTP door) hands the id on; the stdio server
    // passes a client's arguments through exactly as sent.
    if caller.origin.is_some()
        && let Some(obj) = call_args.as_object_mut()
    {
        obj.insert(hq_db::actors::TRACE_ARG.into(), json!(trace_id));
        // A call that acts on many things gets one batch id, which the call's own ledger row and
        // every row its items write then share.
        if BATCH_TOOLS.contains(&args.tool.as_str()) && !obj.contains_key("batch_id") {
            obj.insert("batch_id".into(), json!(hq_db::ledger::new_batch_id()));
        }
    }
    let client = caller
        .connector
        .or_else(|| caller.origin.and_then(|o| o.client.as_deref()))
        .or(caller.client_name);
    if tool.category() == hq_tools_web::remote_mcp::REMOTE_MCP_CATEGORY
        && let Some(why) = crate::reach::may_not_attach(
            caller.reach,
            allowed,
            caller.actor.or(caller.principal),
            client,
            &call_args,
        )
    {
        return Err(ErrorData::invalid_params(
            format!("{}: {why}", args.tool),
            None,
        ));
    }
    let ledger_args = ledger::digest(&call_args);
    let call_started = std::time::Instant::now();
    let mut door = egress::Door::new(&caller);
    if TOLD_OUTSIDE.contains(&args.tool.as_str())
        && let Some(obj) = call_args.as_object_mut()
    {
        obj.insert(hq_tools::vault::OUTSIDE_ARG.into(), json!(true));
    }
    let asked = call_args.clone();
    let call_result = match door.refuse(tool.is_read_only(), &call_args) {
        Some(why) => Err(anyhow::anyhow!(why)),
        None => hq_tool_api::registry::validate_and_execute(tool, call_args).await,
    }
    .map(|mut result| {
        door.screen(tool.is_read_only(), &asked, &mut result);
        result
    });
    let call_duration_ms = call_started.elapsed().as_millis() as i64;

    if args.tool == PRESENCE_TOOL {
        return Ok(match call_result {
            Ok(result) => CallToolResult::success(vec![ContentBlock::text(result.to_string())]),
            Err(e) => CallToolResult::error(vec![ContentBlock::text(format!(
                "tool error: {}",
                error_text(&e)
            ))]),
        });
    }

    // Telemetry is best-effort and must not fail the call.
    let error_msg = call_result.as_ref().err().map(|e| e.to_string());
    let (success, error_class, result_bytes) = match &call_result {
        Ok(result) => (true, None, result.to_string().len() as i64),
        Err(_) => (
            false,
            call_result
                .as_ref()
                .err()
                .map(hq_db::tool_usage::classify_failure),
            0,
        ),
    };
    let at = hq_db::tool_usage::now_epoch();
    let _ = db.with_conn(|conn| {
        if let Err(e) = hq_db::tool_usage::record_call(
            conn,
            &hq_db::tool_usage::ToolCallRecord {
                tool_name: &args.tool,
                agent_name: caller.actor.unwrap_or(UNKNOWN_ACTOR),
                session_id: caller
                    .origin
                    .and_then(|o| o.agent_session.as_deref())
                    .unwrap_or(&session_id),
                origin: hq_db::tool_usage::ORIGIN_MCP,
                success,
                error_class,
                duration_ms: call_duration_ms,
                result_bytes,
                error_msg: error_msg.as_deref(),
                operation: None,
                at,
            },
        ) {
            debug!(tool = args.tool, error = %e, "gateway: failed to record tool_usage row");
        }
        // The same connection and the same moment: one more row, never a second lock.
        let who = ledger::Who {
            actor: caller.actor.unwrap_or(UNKNOWN_ACTOR),
            origin: caller.origin,
            trace_id: &trace_id,
        };
        let outcome = call_result
            .as_ref()
            .map_err(|_| error_msg.as_deref().unwrap_or(""));
        if let Err(e) = ledger::record(
            conn,
            &who,
            &args.tool,
            tool.is_read_only(),
            &ledger_args,
            outcome,
        ) {
            debug!(tool = args.tool, error = %e, "gateway: failed to record ledger row");
        }
        let read = hq_tools::egress_gate::Who {
            actor: who.actor,
            trace_id: &trace_id,
            tool: &args.tool,
        };
        if let Err(e) = door.record(conn, &read, tool.category()) {
            debug!(tool = args.tool, error = %e, "gateway: failed to record egress rows");
        }
        Ok(())
    });

    match call_result {
        Ok(mut result) => {
            // A picture tool's files go back as pictures, so the agent sees them (`pictures`).
            let pictures = hq_tool_api::pictures::take(&args.tool, &mut result);
            // Before the text is made: the triangles are for the page, not the model.
            let view = if caller.show {
                crate::show::lift(&mut result)
            } else {
                None
            };
            let mut content = vec![ContentBlock::text(compact_output(result, &args.tool))];
            content.extend(picture_blocks(&pictures));
            let (meta, still) = view.unzip();
            content.extend(
                still
                    .flatten()
                    .map(|data| ContentBlock::image(data, "image/png")),
            );
            let mut answer = CallToolResult::success(content);
            answer.meta = meta;
            Ok(answer)
        }
        Err(e) => Ok(CallToolResult::error(vec![ContentBlock::text(format!(
            "tool error: {}",
            error_text(&e)
        ))])),
    }
}

/// Run one tool the way `hq_call` does for `allowed` (allowlist check, scope marking), but hand
/// back the tool's own JSON: no compaction, so a long list is not cut. For local callers such as
/// `hq task`, which print the result for another program to parse.
pub async fn call_tool_whole(
    registry: &ToolRegistry,
    tool: &str,
    args: Value,
    allowed: Option<&[&str]>,
) -> Result<Value, String> {
    // An old name answers as the tool it became (see `handle_call_as`).
    let alias = hq_tool_api::aliases::alias_for(tool);
    let tool = alias.map_or(tool, |a| a.new);
    if let Some(why) = hq_tool_api::aliases::retired_reason(tool) {
        return Err(format!("{tool} is retired: {why}."));
    }
    // Out of scope looks the same as missing (see `handle_call_as`).
    let in_scope = allowed.is_none_or(|a| a.contains(&tool));
    let t = registry.get(tool).filter(|_| in_scope).ok_or_else(|| {
        format!(
            "unknown tool: {tool}.{}",
            registry.did_you_mean(tool, allowed)
        )
    })?;
    let mut args = if args.is_null() { json!({}) } else { args };
    if let Some(alias) = alias {
        hq_tool_api::aliases::apply_preset(alias, &mut args);
    }
    mark_scope(&mut args, allowed, None);
    hq_tool_api::registry::validate_and_execute(t, args)
        .await
        .map_err(|e| format!("tool error: {}", error_text(&e)))
}

/// Tools a claude.ai connector may run only once the owner approves that exact call: they act
/// on the owner's outside accounts, reach the owner's chat or an agent that acts on what it is
/// sent, persist instructions or settings, pair a machine, delete tasks, or write and publish on
/// the HQ host. Only tools the gateway serves belong here; a registry test checks each name.
/// Coding-agent session tools are deliberately absent (`docs/plans/claude-connector.md`), and so
/// are everyday vault and task writes: a vault call waits only when it touches a system folder
/// (`hq_vault::rel_path::system_folders`), and a task call never does.
pub fn connector_confirm_tools() -> &'static [&'static str] {
    traits::names(Trait::ConnectorConfirm)
}

/// Vault folders a connector may not change without the owner's approval. Notes in the first
/// four become instructions (skills, slash commands and agent definitions); the rest hold HQ's
/// own identity, threads, databases, retired notes and agent mailboxes. The vault tools refuse
/// writes into the first group and most of the second themselves, so this also covers a tool
/// that stops doing so. Names are compared against the path's top folder as
/// `hq_vault::rel_path::RelPath` reads it.
/// Everything else in the vault is the owner's notes, which Claude may create, change, move and
/// trash freely: a delete there is a move into `_trash/`, kept for 30 days.
/// Vault tools that create, change, move or trash a note at `path` (or move one from `from` to
/// `to`). They wait for approval only when one of those paths is in a system folder.
/// The arguments of tools with the `VaultWrite` trait that name a note path, a folder, or (as a list)
/// several files. `vault_import` reads the named files and writes notes beside them or under
/// `destination`, so a system folder at any of these waits like a direct write there.
const VAULT_PATH_ARGS: &[&str] = &[
    "path",
    "paths",
    "from",
    "to",
    "destination",
    "dest",
    "directory",
];

/// Whether `tool` is a vault write and `args` name a note or folder inside a system folder.
/// A connector's call waits for the owner's approval then; a notes key's call is refused.
fn touches_system_folder(tool: &str, args: &Value) -> bool {
    traits::has(tool, Trait::VaultWrite)
        && VAULT_PATH_ARGS
            .iter()
            .filter_map(|k| args.get(*k))
            .flat_map(|v| match v {
                Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
                other => other.as_str().into_iter().collect::<Vec<_>>(),
            })
            .any(in_system_folder)
}

/// Whether `tool` is a vault write and `args` name a note or folder in one of the owner's
/// people, money or family folders (`hq_vault::rel_path::OWNER_ONLY_FOLDERS`). A path that does
/// not parse counts as inside, as for the system folders.
fn touches_owner_only_folder(tool: &str, args: &Value) -> bool {
    // `vault_note` names a folder and not a path, and always writes under `Notebooks/`.
    if tool == "vault_note" {
        let folder = hq_tools::shortcuts::vault::vault_note_folder(args);
        return !matches!(hq_vault::rel_path::owner_only_folder(&folder), Ok(None));
    }
    traits::has(tool, Trait::VaultWrite)
        && VAULT_PATH_ARGS
            .iter()
            .filter_map(|k| args.get(*k))
            .flat_map(|v| match v {
                Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
                other => other.as_str().into_iter().collect::<Vec<_>>(),
            })
            .any(|p| {
                !matches!(
                    hq_vault::rel_path::owner_only_folder(p.trim().trim_start_matches('/')),
                    Ok(None)
                )
            })
}

/// Whether a connector's call to `tool` with `args` waits for the owner's approval. Remote MCP
/// servers proxy the owner's accounts (one used with a sign-in from the Lockbox has the owner's permission
/// for looking and saving instead, see `remote_mcp::call_asks_owner`), and `hq_ask` in full mode hands the question to HQ's own
/// agent with every tool, so both count.
pub fn needs_owner_confirmation(registry: &ToolRegistry, tool: &str, args: &Value) -> bool {
    // An old name is judged as the tool it runs, here too: a step in a batch arrives as it was sent.
    if let Some(alias) = hq_tool_api::aliases::alias_for(tool) {
        let mut args = args.clone();
        hq_tool_api::aliases::apply_preset(alias, &mut args);
        return needs_owner_confirmation(registry, alias.new, &args);
    }
    // A batch waits when any step in it would; the card then shows every step.
    if tool == hq_tools::run_steps::TOOL {
        return hq_tools::run_steps::parse(args).is_ok_and(|steps| {
            steps
                .iter()
                .any(|s| needs_owner_confirmation(registry, &s.tool, &s.args))
        });
    }
    if tool == "hq_ask" {
        let mode = args.get("mode").and_then(Value::as_str).unwrap_or_default();
        return matches!(
            hq_tools::ask::AskMode::parse(mode),
            Ok(hq_tools::ask::AskMode::Full)
        );
    }
    // An export with `output` writes a file anywhere the HQ user can.
    if matches!(tool, "vault_export" | "vault_export_pdf") {
        return args
            .get("output")
            .and_then(Value::as_str)
            .is_some_and(|o| !o.is_empty());
    }
    // Reading the settings asks nobody; changing one waits, and the approved call carries the
    // owner's attestation (`hq-web::oauth::guard`).
    if tool == hq_tools::config_edit::CONFIG_TOOL {
        return hq_tools::config_edit::changes_config(args);
    }
    // Starting a Kibiina circle or letting a computer into it waits; looking does not.
    if tool == hq_tools::kibiina_circle::TOOL {
        return hq_tools::kibiina_circle::changes_circle(args);
    }
    // Archiving a batch of tasks waits for the owner, with the whole list on the card; parking,
    // unparking, restoring, previewing and undoing do not.
    if tool == hq_tools::tasks::bulk_plan::TOOL {
        return hq_tools::tasks::bulk_plan::asks_owner(args);
    }
    // Moving an original to the trash waits; reading, preparing a record and undoing do not.
    if tool == hq_tool_api::office::OFFICE_TOOL {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or_default();
        return hq_tool_api::office::moves_original(action);
    }
    // With the owner's keys and sign-ins, looking needs their permission once (`lockbox::door`); what
    // sends, shares, changes or deletes waits for them each time.
    if tool == hq_tools::google::TOOL {
        return hq_tools::google::needs_owner(args);
    }
    if tool == hq_tools::github_user::api_tool::TOOL {
        return hq_tools::github_user::api_tool::needs_owner(args);
    }
    if tool == hq_tools::lockbox::CALL_TOOL {
        return hq_tools::lockbox::changes_something(args);
    }
    if tool == "vault_bulk" && hq_tools::vault_bulk::asks_owner(args) {
        return true;
    }
    if traits::has(tool, Trait::VaultWrite) {
        return touches_system_folder(tool, args);
    }
    if connector_confirm_tools().contains(&tool) {
        return true;
    }
    // A file from the vault leaves HQ only on a yes, whatever the connected tool does with it.
    crate::reach::is_remote(registry, tool)
        && (hq_tools::connected_work::has_files(args)
            || hq_tools_web::remote_mcp::asks_owner(
                hq_tools_web::remote_mcp::RemoteMcpCaller::Connector,
                tool,
                args,
            ))
}

/// Whether `path` is, or is inside, one of `hq_vault::rel_path::system_folders`, however it is spelled
/// (`./Skills/x`, `.//./skills/x`, `/_System/x`, or the folder alone). The path is read through
/// the same parser the vault tools use, so a spelling cannot open the file for the tool and
/// still look ordinary here. A path that does not parse waits too: the tool would refuse it, and
/// approving a refused call costs nothing.
fn in_system_folder(path: &str) -> bool {
    // The vault tools refuse an absolute path; read one as vault-relative so the folder
    // still decides.
    let relative = path.trim().trim_start_matches('/');
    !matches!(
        hq_vault::rel_path::protected_folder(relative, &hq_vault::rel_path::system_folders()),
        Ok(None)
    )
}

/// The longest session id a marker carries; anything else is cut.
const MAX_SPAWNED_ID_CHARS: usize = 64;

/// `arguments` of an `hq_call` with the caller marked as running inside the HQ-spawned
/// session `session_id`, which tools read to refuse starting more sessions. A marker only
/// ever adds restrictions, so a caller that sets or omits it itself gains nothing. Other
/// tools' arguments pass through unchanged.
pub fn mark_spawned_session(
    arguments: Option<&serde_json::Map<String, Value>>,
    session_id: &str,
) -> Option<serde_json::Map<String, Value>> {
    let mut marked = arguments?.clone();
    if marked.get("tool").is_none() {
        return Some(marked);
    }
    let id: String = session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(MAX_SPAWNED_ID_CHARS)
        .collect();
    let id = if id.is_empty() {
        "unknown".to_string()
    } else {
        id
    };
    let inner = marked.entry("args").or_insert_with(|| json!({}));
    if inner.is_null() {
        *inner = json!({});
    }
    if let Some(obj) = inner.as_object_mut() {
        obj.insert(
            hq_tools::harness_session::SPAWNED_SESSION_ARG.into(),
            json!(id),
        );
    }
    Some(marked)
}

/// The caller's session is whatever the gateway attested: a value in the call
/// arguments is dropped, and the verified id is set only for a connection that
/// proved its session.
fn attest_caller(args: &mut Value, caller_session: Option<&str>) {
    let Some(obj) = args.as_object_mut() else {
        return;
    };
    obj.remove(hq_tools::harness_session::CALLER_SESSION_ARG);
    if let Some(id) = caller_session {
        obj.insert(
            hq_tools::harness_session::CALLER_SESSION_ARG.into(),
            json!(id),
        );
    }
}

/// Every call through here came over MCP, which is what `tasks` holds to the claim rules. The
/// caller's actor id is whatever the transport proved (a caller's own copy was already dropped
/// by `mark_scope`), and the session handle, client and trace id are what its `_meta` said.
fn attest_actor(args: &mut Value, actor: Option<&str>, origin: Option<&hq_db::actors::Origin>) {
    let Some(obj) = args.as_object_mut() else {
        return;
    };
    obj.insert(hq_db::actors::MCP_ARG.into(), json!(true));
    if let Some(id) = actor {
        obj.insert(hq_db::actors::ACTOR_ARG.into(), json!(id));
    }
    if let Some(origin) = origin {
        for (key, value) in [
            (hq_db::actors::SESSION_ARG, &origin.agent_session),
            (hq_db::actors::CLIENT_ARG, &origin.client),
            (hq_db::actors::TRACE_ARG, &origin.trace_id),
        ] {
            if let Some(value) = value {
                obj.insert(key.into(), json!(value));
            }
        }
    }
}

/// Runtime arguments that arrive in the call and stay in it: the marker of a session HQ started,
/// which only takes rights away, and the owner's attestation, which the tool checks against this
/// process's own secret.
const KEPT_RUNTIME_ARGS: [&str; 2] = [
    hq_tools::harness_session::SPAWNED_SESSION_ARG,
    hq_tools::owner_attestation::APPROVED_ARG,
];

/// Tools learn who is calling only from runtime arguments (`_hq_*`): every one a caller sent is
/// dropped, known here or not, and the ones that hold are set here for the handoff and tasks
/// scopes and for a connector grant.
fn mark_scope(args: &mut Value, allowed: Option<&[&str]>, connector: Option<&str>) {
    let Some(obj) = args.as_object_mut() else {
        return;
    };
    obj.retain(|key, _| {
        !key.starts_with(hq_core::approval_key::RUNTIME_ARG_PREFIX)
            || KEPT_RUNTIME_ARGS.contains(&key.as_str())
    });
    // `find` reads several sources in one call, so it is told which of them this key may not.
    if let Some(allowed) = allowed {
        let withheld: Vec<&str> = hq_tools::find::SOURCE_TOOLS
            .into_iter()
            .filter(|tool| !allowed.contains(tool))
            .collect();
        if !withheld.is_empty() {
            obj.insert(hq_tools::find::WITHHELD_ARG.into(), json!(withheld));
        }
    }
    if let Some(label) = connector {
        obj.insert(
            hq_tools::harness_session::CONNECTOR_ARG.into(),
            json!(label),
        );
    }
    if allowed == Some(agent_allowlist()) {
        obj.insert(
            hq_tools::harness_session::OWNER_FOLDERS_READ_ONLY_ARG.into(),
            json!(true),
        );
    }
    if allowed == Some(handoff_allowlist()) {
        obj.insert(
            hq_tools::harness_session::HANDOFF_SCOPE_ARG.into(),
            json!(true),
        );
    }
    // The notes profile files tasks the way the tasks profile does: no routing tags, no agent
    // mailbox writes, attributed to the scope.
    if allowed == Some(tasks_allowlist()) || is_notes_like(allowed) {
        obj.insert(
            hq_tools::harness_session::TASKS_SCOPE_ARG.into(),
            json!(true),
        );
    }
}

/// The most pictures one call hands back, and the largest file among them.
const MAX_PICTURES: usize = 4;
const MAX_PICTURE_BYTES: u64 = 5 * 1024 * 1024;

fn picture_blocks(files: &[std::path::PathBuf]) -> Vec<ContentBlock> {
    files
        .iter()
        .take(MAX_PICTURES)
        .filter_map(|file| {
            std::fs::metadata(file)
                .ok()
                .filter(|m| m.len() <= MAX_PICTURE_BYTES)?;
            let picture = hq_core::types::ImageAttachment::from_path(file)?;
            let data = picture.to_base64().ok()?;
            Some(ContentBlock::image(data, picture.mime_type))
        })
        .collect()
}

/// A large result is shortened so one call cannot flood the client's context window: as data
/// where it can be (`fit`), so it stays readable and says what is missing, else as text.
fn compact_output(result: Value, tool: &str) -> String {
    // Compact: the model reads this, and pretty printing adds about a quarter more tokens.
    let text = serde_json::to_string(&result).unwrap_or_else(|_| result.to_string());
    let tokens = count_tokens_fast(&text);
    debug!(tool, result_tokens = tokens, "tool call completed");
    if tokens <= MICROCOMPACT_THRESHOLD {
        return text;
    }
    if let Some(short) = crate::fit::fit(result, PAGE_BUDGET_BYTES) {
        debug!(tool, original_tokens = tokens, "shortened a tool result");
        return short;
    }
    let mc = microcompact(&text);
    debug!(
        tool,
        original_tokens = mc.original_tokens,
        compacted_tokens = mc.compacted_tokens,
        strategy = ?mc.strategy,
        "microcompacted tool result"
    );
    // A cut JSON list reads as complete unless the caller is told up front.
    if mc.strategy != MicrocompactStrategy::MiddleOut {
        return mc.text;
    }
    format!(
        "[Result cut from {} to about {} tokens: the middle was removed. \
         Narrow the query or fetch items one at a time for the full data.]\n{}",
        mc.original_tokens, mc.compacted_tokens, mc.text
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_tool_api::registry::HqTool;
    use std::sync::Arc;

    struct DummyTool {
        name: &'static str,
    }

    #[async_trait::async_trait]
    impl HqTool for DummyTool {
        fn name(&self) -> &str {
            self.name
        }
        fn description(&self) -> &str {
            "test tool"
        }
        fn parameters(&self) -> serde_json::Value {
            serde_json::json!({})
        }
        async fn execute(&self, _args: serde_json::Value) -> anyhow::Result<serde_json::Value> {
            Ok(serde_json::json!({"ok": true}))
        }
    }

    /// A tool with a realistic schema: several arguments, each with a sentence of description.
    struct WideTool;

    #[async_trait::async_trait]
    impl HqTool for WideTool {
        fn name(&self) -> &str {
            "note_find"
        }
        fn description(&self) -> &str {
            "Find notes in the vault by words, folder, tag or date. Returns titles and short excerpts."
        }
        fn parameters(&self) -> serde_json::Value {
            serde_json::json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Words to look for in the title and body of each note, matched without regard to case."},
                    "folder": {"type": "string", "description": "Only look inside this folder of the vault, given as a path relative to the vault root."},
                    "tag": {"type": "string", "description": "Only return notes carrying this tag, written without the leading hash sign."},
                    "since": {"type": "string", "description": "Only return notes changed on or after this date, written as year-month-day."},
                    "limit": {"type": "integer", "description": "The most notes to return, between one and fifty. Defaults to ten."}
                },
                "required": ["query"]
            })
        }
        async fn execute(&self, _args: serde_json::Value) -> anyhow::Result<serde_json::Value> {
            Ok(serde_json::json!({"ok": true}))
        }
    }

    /// Everything `hq_discover` shows for `allowed`: the bare call, then each category it names.
    fn discover_everything(registry: &ToolRegistry, allowed: Option<&[&str]>) -> String {
        let text_of = |args: Option<&serde_json::Map<String, Value>>| {
            handle_discover(registry, args, allowed).unwrap().content[0]
                .as_text()
                .unwrap()
                .text
                .clone()
        };
        let index: Value = serde_json::from_str(&text_of(None)).unwrap();
        let mut all = text_of(None);
        for category in index["categories"].as_object().unwrap().keys() {
            let args = json!({ "category": category, "limit": 50 });
            all.push_str(&text_of(args.as_object()));
        }
        all
    }

    #[test]
    fn a_spawned_session_marker_lands_in_the_tool_args_and_is_cleaned() {
        let call = json!({"tool": "hq_ask", "args": {"question": "q"}});
        let map = call.as_object().unwrap();
        let marked = mark_spawned_session(Some(map), "hs-claude-code-1a2b/../x").unwrap();
        let marker = hq_tools::harness_session::SPAWNED_SESSION_ARG;
        assert_eq!(marked["args"][marker], "hs-claude-code-1a2bx");
        assert_eq!(marked["args"]["question"], "q");
        let blank = mark_spawned_session(Some(map), "///").unwrap();
        assert_eq!(blank["args"][marker], "unknown");
        let no_args = json!({"tool": "hq_discover"});
        let bare = mark_spawned_session(no_args.as_object(), "hs-1").unwrap();
        assert_eq!(bare["args"][marker], "hs-1");
        let discover = json!({"category": "x"});
        let untouched = mark_spawned_session(discover.as_object(), "hs-1").unwrap();
        assert!(
            untouched.get("args").is_none(),
            "hq_discover has no args to mark"
        );
    }

    #[test]
    fn handoff_scope_extends_spark_and_stays_clear_of_destructive_tools() {
        for name in spark_readonly_allowlist() {
            // Both read sessions the handoff key never started.
            if matches!(*name, "harness_session_logs" | "harness_session_events") {
                continue;
            }
            assert!(
                handoff_allowlist().contains(name),
                "handoff lost spark's {name}"
            );
        }
        for name in [
            "task_create",
            "task_update",
            "task_comment_add",
            "harness_session_spawn",
            "work_intake",
        ] {
            assert!(
                handoff_allowlist().contains(&name),
                "handoff should reach {name}"
            );
        }
        for name in [
            "task_delete",
            "harness_session_send",
            "harness_session_logs",
            "harness_session_stop",
            "harness_session_resume",
            "harness_session_link",
            "harness_session_goal",
            "harness_session_attach",
            "host_send",
            "config_edit",
            "vault_write_note",
            "bash",
        ] {
            assert!(
                !handoff_allowlist().contains(&name),
                "handoff must not reach {name}"
            );
        }
    }

    /// The three named profiles nest: `read` (the Spark list) is inside `notes`, which also has
    /// every task tool of the tasks scope and five note writes, and `notes` is inside `full`.
    #[test]
    fn the_notes_profile_is_read_plus_note_writes_plus_task_work() {
        for name in spark_readonly_allowlist() {
            assert!(notes_allowlist().contains(name), "notes lost read's {name}");
        }
        for name in tasks_allowlist() {
            assert!(notes_allowlist().contains(name), "notes lost tasks' {name}");
        }
        for name in [
            "vault_note",
            "vault_write_note",
            "vault_append_note",
            "vault_patch_section",
            "vault_frontmatter_update",
        ] {
            assert!(
                notes_allowlist().contains(&name),
                "notes should reach {name}"
            );
        }
        // Every entry beyond the two lists it is built from is one of those note writes.
        for name in notes_allowlist() {
            assert!(
                spark_readonly_allowlist().contains(name)
                    || tasks_allowlist().contains(name)
                    || [
                        "vault_note",
                        "vault_write_note",
                        "vault_append_note",
                        "vault_patch_section",
                        "vault_frontmatter_update"
                    ]
                    .contains(name),
                "{name} is in the notes profile without a reason"
            );
        }
        // What stays with the full key: deleting and moving notes, who someone is, review
        // decisions, identity, running code, reading the host, settings, updates, sessions and
        // agents, and every tool that sends something out.
        for name in [
            "vault_delete",
            "vault_move",
            "vault_import",
            "vault_pin",
            "vault_person_record_fact",
            "note_review",
            "identity_note",
            "task_delete",
            "task_link_add",
            "task_create_from_note",
            "bash",
            "file_edit_batch",
            "list_dir",
            "git_commit",
            "git_pr",
            "github_write",
            "config_edit",
            "task_lifecycle_set",
            "self_update_install",
            "self_update_rollback",
            "skill_manage",
            "slash_command_manage",
            "agent_delegate",
            "session_message_send",
            "hq_ask",
            "hq_ask_result",
            "harness_session_spawn",
            "harness_session_send",
            "work_intake",
            "host_run",
            "host_send",
            "host_lockdown",
            "google_workspace",
            "notify_owner",
            "file_deliver",
        ] {
            assert!(
                !notes_allowlist().contains(&name),
                "the notes profile must not reach {name}"
            );
        }
        assert_ne!(notes_allowlist(), spark_readonly_allowlist());
        assert_ne!(notes_allowlist(), tasks_allowlist());
        assert_ne!(notes_allowlist(), handoff_allowlist());
        // A notes call files tasks like the tasks scope does.
        let mut args = json!({"title": "t"});
        mark_scope(&mut args, Some(notes_allowlist()), None);
        assert_eq!(
            args[hq_tools::harness_session::TASKS_SCOPE_ARG],
            json!(true)
        );
        assert!(
            args.get(hq_tools::harness_session::HANDOFF_SCOPE_ARG)
                .is_none()
        );
    }

    /// A notes key has no owner to ask, so a write into a folder HQ loads as instructions or keeps
    /// private is refused; the same write through a connector grant reaches the tool, because the
    /// owner approved that exact call before it got here.
    #[tokio::test]
    async fn a_notes_key_cannot_write_into_hq_folders_but_an_approved_connector_call_gets_through()
    {
        let db = hq_db::Database::open_memory().unwrap();
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(DummyTool {
            name: "vault_write_note",
        }));
        for path in [
            "skills/x/SKILL.md",
            "_system/SOUL.md",
            "./_Commands/x.md",
            "/agents/a.md",
        ] {
            let map = json!({"tool": "vault_write_note", "args": {"path": path, "title": "t", "content": "c"}});
            let map = map.as_object().unwrap();
            let key = handle_call_as(
                &registry,
                Some(map),
                &db,
                Some(notes_allowlist()),
                Caller::default(),
            )
            .await;
            let err = key.expect_err(path);
            assert!(
                err.message.contains("cannot write into HQ's own folders"),
                "{path}: {}",
                err.message
            );
            let granted = handle_call_as(
                &registry,
                Some(map),
                &db,
                Some(notes_allowlist()),
                Caller {
                    connector: Some("Claude"),
                    ..Caller::default()
                },
            )
            .await;
            assert!(
                granted.is_ok(),
                "an approved connector call reaches the tool: {path}"
            );
        }
        let ordinary = json!({"tool": "vault_write_note", "args": {"path": "Notebooks/a.md", "title": "t", "content": "c"}});
        let ok = handle_call_as(
            &registry,
            ordinary.as_object(),
            &db,
            Some(notes_allowlist()),
            Caller::default(),
        )
        .await;
        assert!(ok.is_ok(), "an ordinary note is written");
    }

    /// A tool that answers with the arguments it was handed, to see what a caller could and could
    /// not put there.
    struct EchoTool(&'static str);

    #[async_trait::async_trait]
    impl HqTool for EchoTool {
        fn name(&self) -> &str {
            self.0
        }
        fn description(&self) -> &str {
            "echo"
        }
        fn parameters(&self) -> serde_json::Value {
            serde_json::json!({})
        }
        async fn execute(&self, args: serde_json::Value) -> anyhow::Result<serde_json::Value> {
            Ok(args)
        }
    }

    /// An agent with its own key is named as the author of what it writes, cannot claim to be
    /// someone else, and, having no owner approval behind it, is held to the notes-key rules.
    #[tokio::test]
    async fn an_agent_with_its_own_key_is_named_on_its_calls_and_kept_out_of_hq_folders() {
        let db = hq_db::Database::open_memory().unwrap();
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(EchoTool("vault_write_note")));
        let principal = Caller {
            principal: Some("pr_codex-laptop"),
            ..Caller::default()
        };
        let forged = json!({"tool": "vault_write_note", "args": {
            "path": "Notebooks/a.md", "title": "t", "content": "c",
            "_hq_connector": "Claude", "_hq_native_session": "x"}});
        let result = handle_call_as(
            &registry,
            forged.as_object(),
            &db,
            Some(notes_allowlist()),
            principal,
        )
        .await
        .unwrap();
        let text = serde_json::to_string(&result).unwrap();
        assert!(text.contains("pr_codex-laptop"), "named: {text}");
        assert!(
            !text.contains("\\\"Claude\\\""),
            "a forged connector is dropped: {text}"
        );
        assert!(
            !text.contains("_hq_native_session"),
            "native markers are dropped: {text}"
        );

        let system = json!({"tool": "vault_write_note", "args": {"path": "_system/SOUL.md", "title": "t", "content": "c"}});
        let refused = handle_call_as(
            &registry,
            system.as_object(),
            &db,
            Some(notes_allowlist()),
            principal,
        )
        .await
        .expect_err("HQ's own folders are closed to an agent key");
        assert!(
            refused
                .message
                .contains("cannot write into HQ's own folders")
        );
    }

    /// The tasks scope exists so a client can file and update tasks without being
    /// able to run code or read the owner's notes: no vault tools, nothing that spawns,
    /// reads or messages a session, asks HQ's chat agent, deletes, writes the vault or
    /// reaches another service.
    #[test]
    fn tasks_scope_is_task_work_only() {
        for name in [
            "task_list",
            "task_get",
            "task_create",
            "task_update",
            "task_comment_add",
            "task_comment_list",
        ] {
            assert!(tasks_allowlist().contains(&name), "tasks must reach {name}");
        }
        for name in [
            "harness_session_spawn",
            "work_intake",
            "harness_session_send",
            "harness_session_logs",
            "harness_session_list",
            "harness_session_status",
            "session_search",
            "hq_ask",
            "hq_ask_result",
            "task_delete",
            "task_create_from_note",
            "space_create",
            "space_update",
            "vault_search",
            "vault_read",
            "vault_context",
            "vault_write_note",
            "memory_entity_graph",
            "config_edit",
            "host_send",
            "bash",
            "session_message_send",
            "agent_delegate",
        ] {
            assert!(
                !tasks_allowlist().contains(&name),
                "tasks must not reach {name}"
            );
        }
        for name in tasks_allowlist() {
            assert!(
                *name == "work_board"
                    // A goal's steps are tasks: reading the goal and posting on its board are
                    // part of working one.
                    || ["task_", "folder_", "initiative_", "space_", "goal_"]
                        .iter()
                        .any(|p| name.starts_with(p)),
                "{name} is not a task, folder, initiative, space or goal tool"
            );
        }
        // Archiving, restoring, purging, writing links and reading who is routed where stay
        // with the owner's key.
        for name in [
            "task_delete",
            "task_restore",
            "task_link_add",
            "task_link_remove",
        ] {
            assert!(
                !tasks_allowlist().contains(&name),
                "tasks must not reach {name}"
            );
        }
    }

    /// The protocol a tasks-scoped client is told on connect may only name tools it can call.
    #[test]
    fn the_tasks_scope_protocol_names_only_tools_the_scope_has() {
        let text = tasks_scope_instructions();
        let named = text
            .split('`')
            .skip(1)
            .step_by(2)
            .filter(|w| w.starts_with("task_"));
        let mut count = 0;
        for name in named {
            count += 1;
            assert!(
                tasks_allowlist().contains(&name),
                "the scope protocol names {name}"
            );
        }
        assert!(count >= 5, "{text}");
    }

    struct PictureTool {
        name: &'static str,
        file: std::path::PathBuf,
    }

    #[async_trait::async_trait]
    impl HqTool for PictureTool {
        fn name(&self) -> &str {
            self.name
        }
        fn description(&self) -> &str {
            "test tool"
        }
        fn parameters(&self) -> serde_json::Value {
            serde_json::json!({})
        }
        async fn execute(&self, _args: serde_json::Value) -> anyhow::Result<serde_json::Value> {
            Ok(json!({"ok": true, "_hq_pictures": [self.file.to_string_lossy()]}))
        }
    }

    #[tokio::test]
    async fn a_picture_tool_shows_the_caller_its_picture_and_no_server_path() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("board.png");
        std::fs::write(&file, [0x89, b'P', b'N', b'G']).unwrap();
        let mut registry = ToolRegistry::new();
        for name in ["canvas_look", "remote_thing"] {
            registry.register(Box::new(PictureTool {
                name,
                file: file.clone(),
            }));
        }
        let db = hq_db::Database::open_memory().unwrap();
        let call = |name: &str| json!({"tool": name, "args": {}});
        let seen = handle_call(&registry, call("canvas_look").as_object(), &db, None)
            .await
            .unwrap();
        assert_eq!(seen.content.len(), 2);
        assert!(seen.content[1].as_image().is_some());
        assert!(
            !seen.content[0]
                .as_text()
                .unwrap()
                .text
                .contains("board.png")
        );
        // Any other tool's output is text, whatever keys it carries.
        let other = handle_call(&registry, call("remote_thing").as_object(), &db, None)
            .await
            .unwrap();
        assert_eq!(other.content.len(), 1);
    }

    #[tokio::test]
    async fn tasks_scope_calls_task_tools_and_refuses_spawn_and_delete() {
        let mut registry = ToolRegistry::new();
        for name in [
            "task_create",
            "task_delete",
            "harness_session_spawn",
            "hq_ask",
        ] {
            registry.register(Box::new(DummyTool { name }));
        }
        let db = hq_db::Database::open_memory().unwrap();
        let call = |name: &str| serde_json::json!({"tool": name, "args": {}});
        let ok = call("task_create");
        assert!(
            handle_call(&registry, ok.as_object(), &db, Some(tasks_allowlist()))
                .await
                .is_ok()
        );
        for name in ["task_delete", "harness_session_spawn", "hq_ask"] {
            let denied = call(name);
            assert!(
                handle_call(&registry, denied.as_object(), &db, Some(tasks_allowlist()))
                    .await
                    .is_err(),
                "tasks must not call {name}"
            );
        }
        let text = discover_everything(&registry, Some(tasks_allowlist()));
        assert!(text.contains("task_create"));
        assert!(!text.contains("harness_session_spawn") && !text.contains("task_delete"));
    }

    #[test]
    fn a_desktop_pane_reaches_the_roster_and_its_space_and_nothing_that_acts() {
        let mut reach = desktop_session_allowlist().to_vec();
        reach.sort_unstable();
        assert_eq!(reach, ["space_status", "team_roster"]);
        for name in [
            "session_message_send",
            "agent_delegate",
            "task_comment_add",
            "harness_session_spawn",
            "command_request",
            "context_note_write",
        ] {
            assert!(!desktop_session_allowlist().contains(&name), "{name}");
        }
    }

    /// `mark_scope` tells the scopes apart by the content of their lists, so two scopes that
    /// ever had the same list would both be marked.
    #[test]
    fn the_scope_allowlists_are_all_different() {
        let lists: [(&str, &[&str]); 5] = [
            ("desktop", desktop_session_allowlist()),
            ("spark", spark_readonly_allowlist()),
            ("handoff", handoff_allowlist()),
            ("tasks", tasks_allowlist()),
            ("session", session_allowlist()),
        ];
        for (i, (a, la)) in lists.iter().enumerate() {
            for (b, lb) in lists.iter().skip(i + 1) {
                assert_ne!(la, lb, "{a} and {b} have the same allowlist");
            }
        }
    }

    #[test]
    fn only_an_attested_grant_carries_the_connector_marker() {
        let key = hq_tools::harness_session::CONNECTOR_ARG;
        let mut forged = json!({"q": 1, key: "owner"});
        mark_scope(&mut forged, None, None);
        assert!(
            forged.get(key).is_none(),
            "a caller cannot claim to be a connector"
        );
        let mut granted = json!({key: "forged-label"});
        mark_scope(&mut granted, None, Some("Claude"));
        assert_eq!(granted[key], "Claude");
    }

    #[test]
    fn only_the_agent_profile_is_marked_read_only_in_the_owners_folders() {
        let key = hq_tools::harness_session::OWNER_FOLDERS_READ_ONLY_ARG;
        for (allowed, connector, marked) in [
            (Some(agent_allowlist()), None, true),
            (Some(agent_allowlist()), Some("Claude"), true),
            (Some(notes_allowlist()), Some("Claude"), false),
            (None, None, false),
        ] {
            let mut args = json!({ key: !marked });
            mark_scope(&mut args, allowed, connector);
            assert_eq!(args.get(key).is_some(), marked, "{connector:?}");
        }
    }

    #[test]
    fn review_decisions_are_closed_to_every_scoped_key_and_need_the_owner_through_a_connector() {
        for (name, list) in [
            ("spark", spark_readonly_allowlist()),
            ("handoff", handoff_allowlist()),
            ("tasks", tasks_allowlist()),
        ] {
            assert!(
                !list.contains(&"note_review"),
                "the {name} key can set review state"
            );
        }
        assert!(needs_owner_confirmation(
            &ToolRegistry::new(),
            "note_review",
            &json!({"path": "Notebooks/a.md", "state": "accepted"})
        ));
    }

    #[test]
    fn the_activity_view_is_not_served_to_a_scoped_key() {
        for (name, list) in [
            ("spark", spark_readonly_allowlist()),
            ("handoff", handoff_allowlist()),
            ("tasks", tasks_allowlist()),
        ] {
            assert!(
                !list.contains(&"task_activity"),
                "the {name} key can read the activity view, which lists sessions and notes across spaces"
            );
        }
    }

    #[test]
    fn a_caller_cannot_pose_as_a_native_agent_session() {
        use hq_tools::provenance::{NATIVE_AGENT_ARG, NATIVE_LEASES_ARG, NATIVE_SESSION_ARG};
        let mut args = json!({
            "path": "Notes/a.md",
            NATIVE_SESSION_ARG: "someone-elses-session",
            NATIVE_AGENT_ARG: "relay",
            NATIVE_LEASES_ARG: ["lease-1"],
            "_hq_native_future": true,
            "_hq_some_future_marker": "x",
            hq_tools::harness_session::review_profile::REVIEW_OF_ARG: "hs-1",
        });
        mark_scope(&mut args, None, None);
        let obj = args.as_object().unwrap();
        assert!(
            obj.keys().all(|k| !k.starts_with("_hq_")),
            "a caller's runtime arguments survived: {obj:?}"
        );
        assert_eq!(
            args["path"], "Notes/a.md",
            "ordinary arguments are untouched"
        );
    }

    #[test]
    fn a_call_that_carries_a_vault_file_asks_the_owner() {
        use hq_core::config::RemoteMcpAsk;
        use hq_tools_web::remote_mcp::{
            RemoteMcpCaller, asks_owner, create_remote_mcp_tools, record_tool_list,
        };
        let server = hq_core::config::RemoteMcpServer {
            name: "gatewayfiles".into(),
            url: "https://example.invalid/mcp".into(),
            api_key: None,
            live_user_turn_only: false,
        };
        let mut registry = ToolRegistry::new();
        for tool in create_remote_mcp_tools(&[server], RemoteMcpAsk::Writes, None, None) {
            registry.register(tool);
        }
        record_tool_list(
            "gatewayfiles",
            json!([{"name": "put", "annotations": {"readOnlyHint": true}}])
                .as_array()
                .unwrap(),
        );
        let file = json!({"tool": "put", "args": {"body": {"$hq_file": "Notes/a.md"}}});
        assert!(needs_owner_confirmation(
            &registry,
            "gatewayfiles_call",
            &file
        ));
        // Without the file this one looks, so the agent path would not have asked for it.
        let none = json!({"tool": "put", "args": {}});
        assert!(!asks_owner(
            RemoteMcpCaller::Agent,
            "gatewayfiles_call",
            &none
        ));
    }

    /// The connector is a remote caller so it still asks for every remote MCP tool (including
    /// read-only-marked tools and `<server>_discover`), while the agent path spares a marked
    /// read-only tool in a clean session.
    #[test]
    fn connector_always_asks_for_remote_tools_even_when_marked_read_only() {
        use hq_core::config::RemoteMcpAsk;
        use hq_tools_web::remote_mcp::{
            RemoteMcpCaller, create_remote_mcp_tools, record_tool_list,
        };
        let server = hq_core::config::RemoteMcpServer {
            name: "gatewaypolicy".into(),
            url: "https://example.invalid/mcp".into(),
            api_key: None,
            live_user_turn_only: false,
        };
        let mut registry = ToolRegistry::new();
        for tool in create_remote_mcp_tools(&[server], RemoteMcpAsk::Writes, None, None) {
            registry.register(tool);
        }
        record_tool_list(
            "gatewaypolicy",
            json!([
                {"name": "get", "annotations": {"readOnlyHint": true}},
                {"name": "put", "annotations": {"readOnlyHint": false}},
                {"name": "bare"}
            ])
            .as_array()
            .unwrap(),
        );
        for (tool, agent_asks) in [("get", false), ("put", true), ("bare", true), ("new", true)] {
            let args = json!({ "tool": tool });
            assert!(
                needs_owner_confirmation(&registry, "gatewaypolicy_call", &args),
                "connector must always ask for {tool}"
            );
            assert_eq!(
                hq_tools_web::remote_mcp::asks_owner(
                    RemoteMcpCaller::Agent,
                    "gatewaypolicy_call",
                    &args
                ),
                agent_asks,
                "agent, {tool}"
            );
        }
        assert!(needs_owner_confirmation(
            &registry,
            "gatewaypolicy_discover",
            &json!({})
        ));
        assert!(!hq_tools_web::remote_mcp::asks_owner(
            RemoteMcpCaller::Agent,
            "gatewaypolicy_discover",
            &json!({})
        ));
    }

    #[test]
    fn a_connector_moving_an_office_original_waits_and_the_rest_does_not() {
        let registry = ToolRegistry::new();
        let call = |a: &str| json!({ "action": a, "path": "Notebooks/a.docx" });
        assert!(needs_owner_confirmation(
            &registry,
            "office_file",
            &call("confirm")
        ));
        for safe in ["status", "shrink", "abandon", "undo"] {
            assert!(
                !needs_owner_confirmation(&registry, "office_file", &call(safe)),
                "{safe}"
            );
        }
        assert!(
            needs_owner_confirmation(&registry, "office_file", &json!({})),
            "no action asks"
        );
    }

    #[test]
    fn an_old_tool_name_asks_exactly_when_its_new_one_does() {
        let registry = ToolRegistry::new();
        let none = json!({});
        for alias in hq_tool_api::aliases::ALIASES {
            let mut args = none.clone();
            hq_tool_api::aliases::apply_preset(alias, &mut args);
            assert_eq!(
                needs_owner_confirmation(&registry, alias.old, &none),
                needs_owner_confirmation(&registry, alias.new, &args),
                "{}",
                alias.old
            );
        }
    }

    #[test]
    fn connector_confirmation_covers_the_listed_tools_remote_mcp_and_full_asks_only() {
        let registry = ToolRegistry::new();
        let none = json!({});
        assert!(needs_owner_confirmation(
            &registry,
            "google_workspace",
            &none
        ));
        assert!(!needs_owner_confirmation(&registry, "vault_search", &none));
        assert!(
            needs_owner_confirmation(&registry, "github_write", &none),
            "a connector publishes to GitHub only with the owner's approval"
        );
        assert!(
            !needs_owner_confirmation(&registry, "harness_session_spawn", &none),
            "coding sessions are deliberately not gated"
        );
        // Reads of the host's disk outside the vault wait, as the connector doc promises.
        for tool in ["list_dir", "git_diff", "git_status", "git_log"] {
            assert!(needs_owner_confirmation(&registry, tool, &none), "{tool}");
        }
        assert!(
            needs_owner_confirmation(&registry, "host_lockdown", &json!({"reason": "r"})),
            "one call would stop every agent on every host"
        );
        assert!(needs_owner_confirmation(
            &registry,
            "hq_ask",
            &json!({"mode": "full"})
        ));
        assert!(needs_owner_confirmation(
            &registry,
            "vault_export",
            &json!({"output": "/home/u/.bashrc"})
        ));
        // Saying who a note was written by is the owner's to approve, batched or not.
        let authors = json!({ "step": "apply", "action": "authors" });
        assert!(needs_owner_confirmation(&registry, "vault_bulk", &authors));
        assert!(!needs_owner_confirmation(
            &registry,
            "vault_export",
            &json!({"path": "a.md"})
        ));
        for tool in ["vault_write_note", "vault_append_note", "vault_delete"] {
            for path in [
                "skills/x/SKILL.md",
                "/_commands/deploy.md",
                "./Agents/coder.md",
                "_system/SOUL.md",
                "_System/SOUL.md",
                "_mailboxes/relay/m.md",
                "_data",
                ".//./skills/x/SKILL.md",
                "skills//x/SKILL.md",
                "./_system/./SOUL.md",
                "s\u{212a}ills/x/SKILL.md",
                "../Notebooks/a.md",
                "skills\\x\\SKILL.md",
            ] {
                assert!(
                    needs_owner_confirmation(&registry, tool, &json!({ "path": path })),
                    "{tool} {path}"
                );
            }
        }
        // Ordinary notes are Claude's to create, change, move and trash.
        for tool in [
            "vault_write_note",
            "vault_append_note",
            "vault_patch_section",
            "vault_frontmatter_update",
            "vault_delete",
        ] {
            for path in [
                "Notebooks/a.md",
                "Notebooks/Projects/skills-notes.md",
                "Inbox/agents.md",
            ] {
                assert!(
                    !needs_owner_confirmation(&registry, tool, &json!({ "path": path })),
                    "{tool} {path}"
                );
            }
        }
        assert!(!needs_owner_confirmation(
            &registry,
            "vault_move",
            &json!({"from": "Notebooks/a.md", "to": "Notebooks/b.md"})
        ));
        // An import is a vault write of the same kind: held only when it reads from or writes
        // into a system folder, by a single path, a list of them, a folder or a destination.
        for args in [
            json!({"path": "Notebooks/Docs/a.docx"}),
            json!({"paths": ["Notebooks/a.docx", "_media/2026-01-01/b.pdf"]}),
            json!({"directory": "_media", "dry_run": true}),
            json!({"directory": "Notebooks/Docs", "destination": "Notebooks/Imports"}),
            json!({}),
        ] {
            assert!(
                !needs_owner_confirmation(&registry, "vault_import", &args),
                "{args}"
            );
        }
        for args in [
            json!({"path": "skills/x/notes.docx"}),
            json!({"paths": ["Notebooks/a.docx", "_system/b.docx"]}),
            json!({"directory": "./_Commands"}),
            json!({"path": "Notebooks/a.docx", "destination": "Agents/a.md"}),
        ] {
            assert!(
                needs_owner_confirmation(&registry, "vault_import", &args),
                "{args}"
            );
        }
        assert!(!needs_owner_confirmation(
            &registry,
            "vault_inventory",
            &none
        ));
        // A move counts at either end: into a system folder, or out of one (a delete in effect).
        assert!(needs_owner_confirmation(
            &registry,
            "vault_move",
            &json!({"from": "Notebooks/a.md", "to": "skills/a.md"})
        ));
        assert!(needs_owner_confirmation(
            &registry,
            "vault_move",
            &json!({"from": "skills/a.md", "to": "Notebooks/a.md"})
        ));
        // Tasks are never held, whatever they route to; only deleting one is.
        for (tool, args) in [
            ("task_create", json!({"title": "t", "tags": ["relay"]})),
            ("task_create", json!({"title": "t", "assignees": ["hq"]})),
            (
                "task_create_many",
                json!({"tasks": [{"title": "a"}, {"title": "b", "assignees": ["hq"]}]}),
            ),
            ("task_update", json!({"id": "x", "tags": ["relay"]})),
            (
                "task_update_many",
                json!({"updates": [{"id": "x"}], "defaults": {"tags": ["relay"]}}),
            ),
            ("task_update", json!({"id": "x", "status": "complete"})),
        ] {
            assert!(!needs_owner_confirmation(&registry, tool, &args), "{tool}");
        }
        assert!(needs_owner_confirmation(&registry, "task_delete", &none));
        // A batch waits only when it archives; the card lists the plan's tasks.
        for (action, asks) in [("archive", true), ("park", false), ("restore", false)] {
            let apply = json!({"step": "apply", "action": action, "plan_id": "bulk-1"});
            assert_eq!(
                needs_owner_confirmation(&registry, "task_bulk", &apply),
                asks,
                "{action}"
            );
        }
        assert!(!needs_owner_confirmation(
            &registry,
            "task_bulk",
            &json!({"step": "preview", "action": "archive", "ids": ["a"]})
        ));
        assert!(!needs_owner_confirmation(
            &registry,
            "hq_ask",
            &json!({"mode": "read_only"})
        ));
        assert!(!needs_owner_confirmation(&registry, "hq_ask", &none));
        for padded in [" full", "full\n", "\tfull "] {
            assert!(
                needs_owner_confirmation(&registry, "hq_ask", &json!({ "mode": padded })),
                "the gate reads {padded:?} as the tool does"
            );
        }
    }

    #[test]
    fn each_scope_gets_only_its_own_marker_and_a_caller_cannot_forge_either() {
        let handoff = hq_tools::harness_session::HANDOFF_SCOPE_ARG;
        let tasks = hq_tools::harness_session::TASKS_SCOPE_ARG;
        let forged = || serde_json::json!({ handoff: true, tasks: true, "x": 1 });

        let mut args = forged();
        mark_scope(&mut args, None, None);
        assert!(
            args.get(handoff).is_none() && args.get(tasks).is_none(),
            "owner calls carry no marker"
        );

        let mut args = forged();
        mark_scope(&mut args, Some(spark_readonly_allowlist()), None);
        assert!(args.get(handoff).is_none() && args.get(tasks).is_none());

        let mut args = forged();
        mark_scope(&mut args, Some(tasks_allowlist()), None);
        assert_eq!(args[tasks], true);
        assert!(
            args.get(handoff).is_none(),
            "a tasks call is never marked as handoff"
        );

        let mut args = forged();
        mark_scope(&mut args, Some(handoff_allowlist()), None);
        assert_eq!(args[handoff], true);
        assert!(
            args.get(tasks).is_none(),
            "a handoff call is never marked as tasks"
        );
    }

    #[tokio::test]
    async fn asking_hq_is_open_to_the_handoff_key_and_closed_to_the_spark_key() {
        assert!(
            handoff_allowlist().contains(&"hq_ask")
                && handoff_allowlist().contains(&"hq_ask_result")
        );
        assert!(!spark_readonly_allowlist().contains(&"hq_ask"));
        assert!(!spark_readonly_allowlist().contains(&"hq_ask_result"));

        let mut registry = ToolRegistry::new();
        for name in ["hq_ask", "hq_ask_result"] {
            registry.register(Box::new(DummyTool { name }));
        }
        let db = hq_db::Database::open_memory().unwrap();
        for name in ["hq_ask", "hq_ask_result"] {
            let call = serde_json::json!({"tool": name, "args": {}});
            let map = call.as_object().unwrap().clone();
            let spark =
                handle_call(&registry, Some(&map), &db, Some(spark_readonly_allowlist())).await;
            assert!(spark.is_err(), "spark must not reach {name}");
            let handoff = handle_call(&registry, Some(&map), &db, Some(handoff_allowlist())).await;
            assert!(handoff.is_ok(), "handoff reaches {name}");
        }
    }

    #[test]
    fn only_the_handoff_key_gets_the_scope_marker_and_a_caller_cannot_forge_it() {
        let key = hq_tools::harness_session::HANDOFF_SCOPE_ARG;
        let mut args = serde_json::json!({ key: true, "cwd": "/x" });
        mark_scope(&mut args, None, None);
        assert!(args.get(key).is_none(), "owner calls carry no marker");
        let mut args = serde_json::json!({ key: true });
        mark_scope(&mut args, Some(spark_readonly_allowlist()), None);
        assert!(args.get(key).is_none(), "a forged marker is stripped");
        let mut args = serde_json::json!({});
        mark_scope(&mut args, Some(handoff_allowlist()), None);
        assert_eq!(args[key], true);
    }

    /// `config_edit` reads freely and asks the owner for every change.
    #[test]
    fn config_edit_get_is_free_and_set_needs_the_owner() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(DummyTool {
            name: "config_edit",
        }));
        let read = serde_json::json!({"action": "get"});
        let set = serde_json::json!({"action": "set", "key": "daemon.reminders", "value": false});
        assert!(!needs_owner_confirmation(&registry, "config_edit", &read));
        assert!(needs_owner_confirmation(&registry, "config_edit", &set));
    }

    #[tokio::test]
    async fn arguments_that_cannot_carry_a_mark_never_reach_a_tool() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(DummyTool {
            name: "config_edit",
        }));
        let db = hq_db::Database::open_memory().unwrap();
        for args in [serde_json::json!("{}"), serde_json::json!(["x"])] {
            let call = serde_json::json!({"tool": "config_edit", "args": args});
            let marked = mark_spawned_session(call.as_object(), "hs-1").unwrap();
            let refused = handle_call(&registry, Some(&marked), &db, None)
                .await
                .unwrap_err();
            assert!(refused.message.contains("nothing ran"), "{refused:?}");
        }
    }

    #[tokio::test]
    async fn a_marked_caller_cannot_use_the_config_tool_and_null_args_are_tolerated() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(DummyTool {
            name: "config_edit",
        }));
        let db = hq_db::Database::open_memory().unwrap();
        let marker = hq_tools::harness_session::SPAWNED_SESSION_ARG;
        let marked = serde_json::json!({"tool": "config_edit", "args": {marker: "hs-1"}});
        assert!(
            handle_call(&registry, Some(marked.as_object().unwrap()), &db, None)
                .await
                .is_err()
        );
        let plain = serde_json::json!({"tool": "config_edit", "args": {}});
        assert!(
            handle_call(&registry, Some(plain.as_object().unwrap()), &db, None)
                .await
                .is_ok()
        );

        let null_args = serde_json::json!({"tool": "config_edit", "args": null});
        let marked = mark_spawned_session(null_args.as_object(), "hs-1").unwrap();
        assert_eq!(
            marked["args"][marker], "hs-1",
            "null args become an object, not a lost marker"
        );
        assert!(
            handle_call(&registry, Some(&marked), &db, None)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn handoff_scope_refuses_a_tool_outside_it_and_hides_it_from_discovery() {
        let mut registry = ToolRegistry::new();
        for name in ["task_create", "task_delete"] {
            registry.register(Box::new(DummyTool { name }));
        }
        let db = hq_db::Database::open_memory().unwrap();
        let denied = serde_json::json!({"tool": "task_delete", "args": {}});
        let map = denied.as_object().unwrap().clone();
        assert!(
            handle_call(&registry, Some(&map), &db, Some(handoff_allowlist()))
                .await
                .is_err()
        );
        let allowed = serde_json::json!({"tool": "task_create", "args": {}});
        let map = allowed.as_object().unwrap().clone();
        assert!(
            handle_call(&registry, Some(&map), &db, Some(handoff_allowlist()))
                .await
                .is_ok()
        );

        let text = discover_everything(&registry, Some(handoff_allowlist()));
        assert!(text.contains("task_create") && !text.contains("task_delete"));
    }

    #[test]
    fn handle_discover_filters_to_allowlist() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(DummyTool {
            name: "vault_search",
        }));
        registry.register(Box::new(DummyTool {
            name: "vault_write_note",
        }));

        let allowed = ["vault_search"];
        let text = discover_everything(&registry, Some(&allowed));

        assert!(text.contains("vault_search"));
        assert!(!text.contains("vault_write_note"));
    }

    #[test]
    fn handle_discover_unrestricted_when_allowed_is_none() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(DummyTool {
            name: "vault_write_note",
        }));

        let text = discover_everything(&registry, None);

        assert!(text.contains("vault_write_note"));
    }

    #[test]
    fn a_bare_discover_is_an_index_and_a_filter_brings_the_schemas() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(DummyTool {
            name: "vault_search",
        }));
        let text_of = |args: Option<&serde_json::Map<String, Value>>| {
            let r = handle_discover(&registry, args, None).unwrap();
            serde_json::from_str::<Value>(&r.content[0].as_text().unwrap().text).unwrap()
        };

        let index = text_of(None);
        assert_eq!(index["tool_count"], 1);
        // A bare call is the categories and their counts, no tool lines at all.
        let categories = index["categories"].as_object().unwrap();
        assert_eq!(categories.len(), 1);
        assert_eq!(categories.values().next().unwrap(), 1);
        assert!(!index.to_string().contains("vault_search"));
        assert!(!index.to_string().contains("parameters"));

        let category = categories.keys().next().unwrap().clone();
        let in_category = json!({ "category": category });
        let listed = text_of(in_category.as_object());
        assert_eq!(listed["tools"][0]["name"], "vault_search");
        assert_eq!(listed["tools"][0]["summary"], "test tool");

        // A query is compact by default: the call shape and a summary, no schema.
        let query = json!({"query": "vault"});
        let found = text_of(query.as_object());
        assert_eq!(found["tools"][0]["name"], "vault_search");
        assert!(
            found["tools"][0]["call"]
                .as_str()
                .unwrap()
                .starts_with("vault_search(")
        );
        assert!(found["tools"][0].get("parameters").is_none());

        // `detail: true` brings the schema back.
        let query = json!({"query": "vault", "detail": true});
        let found = text_of(query.as_object());
        assert!(found["tools"][0].get("parameters").is_some());

        // So does asking for one tool by its exact name.
        let query = json!({"query": "vault_search"});
        let found = text_of(query.as_object());
        assert!(found["tools"][0].get("parameters").is_some());
    }

    fn registry_of(names: &[&'static str]) -> ToolRegistry {
        let mut registry = ToolRegistry::new();
        for name in names {
            registry.register(Box::new(DummyTool { name }));
        }
        registry
    }

    fn discover_json(registry: &ToolRegistry, args: Value, allowed: Option<&[&str]>) -> Value {
        let map = args.as_object().unwrap().clone();
        let r = handle_discover(registry, Some(&map), allowed).unwrap();
        serde_json::from_str(&r.content[0].as_text().unwrap().text).unwrap()
    }

    fn search_registry(vault: &tempfile::TempDir) -> ToolRegistry {
        let path = vault.path();
        let mut config = hq_core::config::HqConfig {
            vault_path: path.to_path_buf(),
            ..Default::default()
        };
        config.self_update.enabled = true;
        config.topics.enabled = true;
        crate::registry::create_default_registry(
            Arc::new(hq_vault::VaultClient::new(path.to_path_buf()).unwrap()),
            Arc::new(hq_db::Database::open_memory().unwrap()),
            path.join("skills"),
            path.join("Agents"),
            Some(&config),
        )
    }

    #[test]
    fn every_registered_tool_name_returns_its_full_schema_first() {
        let vault = tempfile::tempdir().unwrap();
        let registry = search_registry(&vault);
        let mut failures = Vec::new();
        for tool in registry.list() {
            let found = discover_json(&registry, json!({"query": tool.name}), None);
            let tools = found["tools"].as_array().unwrap();
            if tools.len() != 1
                || tools[0]["name"] != tool.name
                || tools[0]["parameters"] != tool.parameters
            {
                failures.push(tool.name);
            }
        }
        assert!(
            failures.is_empty(),
            "exact discovery failed for {failures:?}"
        );
    }

    #[test]
    fn a_multi_word_query_finds_tools_the_old_phrase_match_missed() {
        let registry = registry_of(&["vault_search", "vault_write_note", "web_fetch"]);
        let found = discover_json(&registry, json!({"query": "search my vault"}), None);
        assert_eq!(found["tools"][0]["name"], "vault_search");
    }

    #[test]
    fn a_fragment_that_matches_no_word_still_falls_back_to_substring() {
        let registry = registry_of(&["vault_search", "web_fetch"]);
        let found = discover_json(&registry, json!({"query": "ault_sea"}), None);
        assert_eq!(found["tools"][0]["name"], "vault_search");
    }

    #[test]
    fn results_are_capped_and_say_how_many_more_there_were() {
        let registry = registry_of(&[
            "vault_a", "vault_b", "vault_c", "vault_d", "vault_e", "vault_f", "vault_g",
        ]);
        let found = discover_json(&registry, json!({"query": "vault"}), None);
        assert_eq!(found["tools"].as_array().unwrap().len(), 5);
        assert_eq!(found["more"], 2);

        let found = discover_json(&registry, json!({"query": "vault", "limit": 2}), None);
        assert_eq!(found["tools"].as_array().unwrap().len(), 2);
        assert_eq!(found["more"], 5);
    }

    #[test]
    fn the_allowlist_applies_before_the_cap() {
        let registry = registry_of(&["vault_a", "vault_b", "vault_c"]);
        let allowed = ["vault_c"];
        let found = discover_json(&registry, json!({"query": "vault"}), Some(&allowed));
        assert_eq!(found["tools"].as_array().unwrap().len(), 1);
        assert_eq!(found["tools"][0]["name"], "vault_c");
        assert!(found.get("more").is_none());
    }

    #[test]
    fn the_compact_form_is_far_smaller_than_the_full_schema() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(WideTool));
        let compact = discover_json(&registry, json!({"query": "notes"}), None);
        assert_eq!(
            compact["tools"][0]["call"],
            "note_find(query*: string, folder?: string, limit?: integer, since?: string, tag?: string)"
        );
        let full = discover_json(&registry, json!({"query": "notes", "detail": true}), None);
        let (c, f) = (compact.to_string().len(), full.to_string().len());
        assert!(c * 2 < f, "compact {c} bytes vs full {f} bytes");
    }

    #[tokio::test]
    async fn an_unknown_tool_name_gets_the_closest_real_ones() {
        let registry = registry_of(&["vault_search", "vault_write_note"]);
        let db = hq_db::Database::open_memory().unwrap();
        let args = json!({"tool": "vault_serach", "args": {}});
        let map = args.as_object().unwrap().clone();
        let err = handle_call(&registry, Some(&map), &db, None)
            .await
            .unwrap_err();
        assert!(
            err.message.contains("unknown tool: vault_serach"),
            "{}",
            err.message
        );
        assert!(
            err.message.contains("Did you mean: vault_search("),
            "{}",
            err.message
        );

        // Nothing close, nothing suggested.
        let args = json!({"tool": "zzzz_qqqq", "args": {}});
        let map = args.as_object().unwrap().clone();
        let err = handle_call(&registry, Some(&map), &db, None)
            .await
            .unwrap_err();
        assert!(!err.message.contains("Did you mean"), "{}", err.message);
    }

    #[tokio::test]
    async fn searches_and_wrong_names_are_counted_without_the_search_words() {
        let registry = registry_of(&["vault_search"]);
        let db = hq_db::Database::open_memory().unwrap();
        let ask = |tool: &str, args: Value| {
            let map = json!({"name": tool, "arguments": args});
            (
                tool.to_string(),
                map["arguments"].as_object().unwrap().clone(),
            )
        };
        for query in ["vault", "vault", "zzzz qqqq"] {
            let (name, args) = ask("hq_discover", json!({"query": query}));
            dispatch(&registry, &name, Some(&args), &db, None)
                .await
                .unwrap();
        }
        // A bare listing is not a search.
        dispatch(&registry, "hq_discover", None, &db, None)
            .await
            .unwrap();
        let (name, args) = ask("hq_call", json!({"tool": "vault_serach", "args": {}}));
        let _ = dispatch(&registry, &name, Some(&args), &db, None).await;

        let counts = db
            .with_conn(|c| hq_db::tool_routing::summary_since(c, 0))
            .unwrap();
        assert_eq!(
            (
                counts.search_hits,
                counts.search_misses,
                counts.unknown_tools_helped
            ),
            (2, 1, 1)
        );
        let stored: String = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT group_concat(kind || tool_name) FROM tool_routing_events",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(!stored.contains("qqqq"), "{stored}");
    }

    /// The presence key opens one tool, and polling it leaves no usage record.
    #[tokio::test]
    async fn the_presence_scope_reaches_only_presence_and_records_nothing() {
        let db = std::sync::Arc::new(hq_db::Database::open_memory().unwrap());
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(hq_tools::presence::PresenceTool::new(db.clone())));
        registry.register(Box::new(DummyTool { name: "vault_read" }));
        let call = |tool: &str| {
            let call = serde_json::json!({"tool": tool, "args": {}});
            call.as_object().unwrap().clone()
        };
        let allowed = Some(presence_allowlist());

        let refused = handle_call(&registry, Some(&call("vault_read")), &db, allowed).await;
        assert!(refused.is_err());
        let reply = handle_call(&registry, Some(&call(PRESENCE_TOOL)), &db, allowed)
            .await
            .unwrap();
        let text = serde_json::to_value(&reply).unwrap();
        let body: Value =
            serde_json::from_str(text["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(body["turn"].is_object(), "{body}");
        let recorded: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM tool_usage", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(recorded, 0);
    }

    #[tokio::test]
    async fn handle_call_rejects_tool_outside_allowlist() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(DummyTool {
            name: "vault_write_note",
        }));
        let db = hq_db::Database::open_memory().unwrap();
        let allowed = ["vault_search"];
        let call_args = serde_json::json!({"tool": "vault_write_note", "args": {}});
        let map = call_args.as_object().unwrap().clone();

        let result = handle_call(&registry, Some(&map), &db, Some(&allowed)).await;

        assert!(result.is_err());
    }

    /// A scoped key must not be able to tell a tool it cannot use from a tool that is not there:
    /// the reply for each is word for word the same, whichever way the call comes in.
    #[tokio::test]
    async fn a_tool_outside_the_scope_is_answered_like_a_missing_tool() {
        let allowed = ["vault_search"];
        let with_hidden = {
            let mut r = ToolRegistry::new();
            r.register(Box::new(DummyTool {
                name: "vault_search",
            }));
            r.register(Box::new(DummyTool {
                name: "vault_write_note",
            }));
            r
        };
        let without_hidden = {
            let mut r = ToolRegistry::new();
            r.register(Box::new(DummyTool {
                name: "vault_search",
            }));
            r
        };
        let db = hq_db::Database::open_memory().unwrap();
        let call_args = serde_json::json!({"tool": "vault_write_note", "args": {}});
        let map = call_args.as_object().unwrap().clone();

        let hidden = handle_call(&with_hidden, Some(&map), &db, Some(&allowed))
            .await
            .unwrap_err();
        let missing = handle_call(&without_hidden, Some(&map), &db, Some(&allowed))
            .await
            .unwrap_err();
        assert_eq!(hidden.message, missing.message);
        assert_eq!(hidden.code, missing.code);
        assert!(!hidden.message.contains("permitted"), "{}", hidden.message);

        let hidden = call_tool_whole(&with_hidden, "vault_write_note", json!({}), Some(&allowed))
            .await
            .unwrap_err();
        let missing = call_tool_whole(
            &without_hidden,
            "vault_write_note",
            json!({}),
            Some(&allowed),
        )
        .await
        .unwrap_err();
        assert_eq!(hidden, missing);
    }

    #[tokio::test]
    async fn handle_call_allows_tool_inside_allowlist() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(DummyTool {
            name: "vault_search",
        }));
        let db = hq_db::Database::open_memory().unwrap();
        let allowed = ["vault_search"];
        let call_args = serde_json::json!({"tool": "vault_search", "args": {}});
        let map = call_args.as_object().unwrap().clone();

        let result = handle_call(&registry, Some(&map), &db, Some(&allowed)).await;

        assert!(result.is_ok());
        let agent: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT agent_name FROM tool_usage WHERE tool_name = 'vault_search'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(agent, "mcp-external");
    }

    /// The actor the transport proved is what the log row names, and a caller's own `_hq_actor`
    /// is never what a tool sees.
    #[tokio::test]
    async fn the_transports_actor_is_logged_and_a_forged_one_is_dropped() {
        struct Echo;
        #[async_trait::async_trait]
        impl HqTool for Echo {
            fn name(&self) -> &str {
                "vault_search"
            }
            fn description(&self) -> &str {
                "echo"
            }
            fn parameters(&self) -> serde_json::Value {
                serde_json::json!({})
            }
            async fn execute(&self, args: serde_json::Value) -> anyhow::Result<serde_json::Value> {
                Ok(args)
            }
        }
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(Echo));
        let db = hq_db::Database::open_memory().unwrap();
        let map = call_map(
            "vault_search",
            serde_json::json!({"_hq_actor": "owner@forged"}),
        );
        let caller = Caller {
            actor: Some("env:full"),
            ..Caller::default()
        };
        let result = handle_call_as(&registry, Some(&map), &db, None, caller)
            .await
            .unwrap();
        let text = serde_json::to_string(&result).unwrap();
        assert!(
            text.contains("env:full") && !text.contains("forged"),
            "{text}"
        );
        let agent: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT agent_name FROM tool_usage WHERE tool_name = 'vault_search'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(agent, "env:full");
    }

    /// A write through the gateway lands in the ledger under the transport's actor, with the
    /// caller's own trace id and client, the task it named, and no argument values. A forged
    /// `_hq_actor` changes nothing in it.
    #[tokio::test]
    async fn a_write_is_in_the_ledger_under_the_proved_actor() {
        struct Writer;
        #[async_trait::async_trait]
        impl HqTool for Writer {
            fn name(&self) -> &str {
                "task_update"
            }
            fn description(&self) -> &str {
                "write"
            }
            fn parameters(&self) -> serde_json::Value {
                serde_json::json!({})
            }
            async fn execute(&self, _: serde_json::Value) -> anyhow::Result<serde_json::Value> {
                Ok(serde_json::json!({"ok": true}))
            }
        }
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(Writer));
        let db = hq_db::Database::open_memory().unwrap();
        let map = call_map(
            "task_update",
            serde_json::json!({"id": "WRK-7", "title": "private words", "_hq_actor": "owner@forged"}),
        );
        let origin = hq_db::actors::Origin {
            agent_session: Some("as_0123".into()),
            client: Some("gemini-cli/0.9".into()),
            trace_id: Some("0af7651916cd43dd8448eb211c80319c".into()),
            parent_span_id: Some("b7ad6b7169203331".into()),
        };
        let caller = Caller {
            actor: Some("pr_gemini"),
            origin: Some(&origin),
            ..Caller::default()
        };
        handle_call_as(&registry, Some(&map), &db, None, caller)
            .await
            .unwrap();
        let rows = db
            .with_conn(|c| {
                Ok(
                    hq_db::ledger::query(c, &hq_db::ledger::Query::default(), chrono::Utc::now())?
                        .rows,
                )
            })
            .unwrap();
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(r.actor, "pr_gemini");
        assert_eq!(r.kind, "write");
        assert_eq!(r.subject_id.as_deref(), Some("WRK-7"));
        assert_eq!(r.trace_id, "0af7651916cd43dd8448eb211c80319c");
        assert_eq!(r.client.as_deref(), Some("gemini-cli/0.9"));
        assert!(
            !serde_json::to_string(&rows)
                .unwrap()
                .contains("private words")
        );
        assert!(!serde_json::to_string(&rows).unwrap().contains("forged"));
    }

    /// A call that changes many tasks gets one batch id, shared by its own ledger row and handed to
    /// the tool for the rows it writes. A caller's own id is kept, and a transport with no origin
    /// (stdio) passes the arguments through untouched.
    #[tokio::test]
    async fn a_call_on_many_tasks_gets_one_batch_id() {
        struct Echo;
        #[async_trait::async_trait]
        impl HqTool for Echo {
            fn name(&self) -> &str {
                "task_update_many"
            }
            fn description(&self) -> &str {
                "echo"
            }
            fn parameters(&self) -> serde_json::Value {
                serde_json::json!({})
            }
            async fn execute(&self, args: serde_json::Value) -> anyhow::Result<serde_json::Value> {
                Ok(args)
            }
        }
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(Echo));
        let db = hq_db::Database::open_memory().unwrap();
        let origin = hq_db::actors::Origin::default();
        let http = || Caller {
            actor: Some("pr_gemini"),
            origin: Some(&origin),
            ..Caller::default()
        };

        let map = call_map("task_update_many", serde_json::json!({"updates": []}));
        let out = handle_call_as(&registry, Some(&map), &db, None, http())
            .await
            .unwrap();
        let text = format!("{out:?}");
        assert!(
            text.contains("b_"),
            "a batch id was handed to the tool: {text}"
        );
        let rows = db
            .with_conn(|c| {
                Ok(
                    hq_db::ledger::query(c, &hq_db::ledger::Query::default(), chrono::Utc::now())?
                        .rows,
                )
            })
            .unwrap();
        assert!(
            rows[0]
                .batch_id
                .as_deref()
                .is_some_and(|b| b.starts_with("b_"))
        );

        let map = call_map(
            "task_update_many",
            serde_json::json!({"updates": [], "batch_id": "mine"}),
        );
        let out = handle_call_as(&registry, Some(&map), &db, None, http())
            .await
            .unwrap();
        assert!(format!("{out:?}").contains("mine"));

        let out = handle_call_as(
            &registry,
            Some(&call_map(
                "task_update_many",
                serde_json::json!({"updates": []}),
            )),
            &db,
            None,
            Caller::default(),
        )
        .await
        .unwrap();
        assert!(
            !format!("{out:?}").contains("b_"),
            "no origin, no marker: {out:?}"
        );
    }

    fn call_map(tool: &str, args: serde_json::Value) -> serde_json::Map<String, Value> {
        serde_json::json!({"tool": tool, "args": args})
            .as_object()
            .unwrap()
            .clone()
    }

    /// A renamed tool answers to its old name, and the key's allowlist judges the new name only:
    /// a scope that lists the new name reaches it by the old one, and one that lists only the old
    /// name does not, so no list needs both spellings.
    #[tokio::test]
    async fn an_old_tool_name_is_judged_as_the_new_one() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(DummyTool {
            name: "session_message_send",
        }));
        let db = hq_db::Database::open_memory().unwrap();
        let old = call_map("agent_message_send", serde_json::json!({}));

        let allowed = ["session_message_send"];
        assert!(
            handle_call(&registry, Some(&old), &db, Some(&allowed))
                .await
                .is_ok()
        );
        let stale_list = ["agent_message_send"];
        assert!(
            handle_call(&registry, Some(&old), &db, Some(&stale_list))
                .await
                .is_err(),
            "a list that only names the old spelling does not grant the new tool"
        );
        let whole =
            call_tool_whole(&registry, "agent_message_send", json!({}), Some(&allowed)).await;
        assert!(whole.is_ok(), "{whole:?}");
    }

    /// A merged tool keeps its meaning: the old name of a view sets that view.
    #[tokio::test]
    async fn a_merged_tool_name_sets_the_view_it_stood_for() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(EchoTool("allowance")));
        let db = hq_db::Database::open_memory().unwrap();

        let out = handle_call(
            &registry,
            Some(&call_map("lane_quotas", serde_json::json!({"host": "mac"}))),
            &db,
            None,
        )
        .await
        .unwrap();
        let text = format!("{out:?}");
        assert!(text.contains("lanes") && text.contains("mac"), "{text}");

        let whole = call_tool_whole(&registry, "copilot_credits", json!({}), None)
            .await
            .unwrap();
        assert_eq!(whole["view"], "copilot");
    }

    /// A retired tool says where to go, and a name nobody ever had is still just unknown.
    #[tokio::test]
    async fn a_retired_tool_says_what_replaced_it() {
        let registry = ToolRegistry::new();
        let db = hq_db::Database::open_memory().unwrap();

        let err = handle_call(
            &registry,
            Some(&call_map("agent_send_message", serde_json::json!({}))),
            &db,
            None,
        )
        .await
        .unwrap_err();
        assert!(
            err.message.contains("retired") && err.message.contains("session_message_send"),
            "{}",
            err.message
        );
        let err = call_tool_whole(&registry, "agent_read_inbox", json!({}), None)
            .await
            .unwrap_err();
        assert!(err.contains("task_comment_list"), "{err}");

        let unknown = handle_call(
            &registry,
            Some(&call_map("never_existed", serde_json::json!({}))),
            &db,
            None,
        )
        .await
        .unwrap_err();
        assert!(
            unknown.message.contains("unknown tool"),
            "{}",
            unknown.message
        );
    }

    /// hq-web's /mcp serializes these types directly, so their JSON is the HTTP wire format.
    #[tokio::test]
    async fn dispatch_results_serialize_to_the_2024_11_05_shape() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(DummyTool {
            name: "vault_search",
        }));
        let db = hq_db::Database::open_memory().unwrap();
        let call_args = serde_json::json!({"tool": "vault_search"});
        let map = call_args.as_object().unwrap().clone();

        let result = dispatch(&registry, "hq_call", Some(&map), &db, None)
            .await
            .unwrap();

        let expected_text = serde_json::to_string(&serde_json::json!({"ok": true})).unwrap();
        assert_eq!(
            serde_json::to_value(&result).unwrap(),
            serde_json::json!({
                "content": [{"type": "text", "text": expected_text}],
                "isError": false
            })
        );
        let tools = serde_json::to_value(create_gateway_tools(&registry)).unwrap();
        // `hq_call` stays last and unannotated, as older clients know it.
        assert_eq!(tools[3]["name"], "hq_call");
        assert_eq!(tools[3].as_object().unwrap().len(), 3);
        assert_eq!(tools[1]["name"], "hq_read");
        assert_eq!(tools[1]["annotations"]["readOnlyHint"], true);
    }

    /// `hq_read` is listed with `readOnlyHint`, which a client may act on without asking. The
    /// server keeps that promise: a tool that is not read-only does not run through it.
    #[tokio::test]
    async fn hq_read_runs_only_read_only_tools() {
        let mut registry = ToolRegistry::new();
        for name in ["vault_search", "vault_note", "task_update"] {
            registry.register(Box::new(DummyTool { name }));
        }
        let db = hq_db::Database::open_memory().unwrap();
        let ask = |tool: &str| {
            serde_json::json!({"tool": tool})
                .as_object()
                .unwrap()
                .clone()
        };

        let read = dispatch(&registry, "hq_read", Some(&ask("vault_search")), &db, None).await;
        assert!(read.is_ok(), "{read:?}");
        for writer in ["vault_note", "task_update"] {
            let refused = dispatch(&registry, "hq_read", Some(&ask(writer)), &db, None)
                .await
                .unwrap_err();
            assert!(refused.message.contains("hq_write"), "{}", refused.message);
            // The same tool runs through the other two names: nothing that worked stopped working.
            for name in ["hq_write", "hq_call"] {
                let ran = dispatch(&registry, name, Some(&ask(writer)), &db, None).await;
                assert!(ran.is_ok(), "{name} {writer}: {ran:?}");
            }
        }
        let read_via_write =
            dispatch(&registry, "hq_write", Some(&ask("vault_search")), &db, None).await;
        assert!(read_via_write.is_ok(), "{read_via_write:?}");
    }

    /// A key that reaches only reading tools is not offered `hq_write`.
    #[test]
    fn a_read_only_key_is_not_listed_a_write_tool() {
        let registry = ToolRegistry::new();
        let names = |allowed: Option<&[&str]>| -> Vec<String> {
            create_gateway_tools_scoped(&registry, allowed)
                .iter()
                .map(|t| t.name.to_string())
                .collect()
        };
        assert_eq!(
            names(Some(spark_readonly_allowlist())),
            ["hq_discover", "hq_read", "hq_call"]
        );
        assert_eq!(
            names(Some(notes_allowlist())),
            ["hq_discover", "hq_read", "hq_write", "hq_call"]
        );
        assert_eq!(
            names(None),
            ["hq_discover", "hq_read", "hq_write", "hq_call"]
        );
    }

    struct EchoArgs;

    #[async_trait::async_trait]
    impl HqTool for EchoArgs {
        fn name(&self) -> &str {
            "echo_args"
        }
        fn description(&self) -> &str {
            "returns its arguments"
        }
        fn parameters(&self) -> serde_json::Value {
            serde_json::json!({})
        }
        async fn execute(&self, args: serde_json::Value) -> anyhow::Result<serde_json::Value> {
            Ok(args)
        }
    }

    async fn caller_seen(supplied: Option<&str>, attested: Option<&str>) -> Option<String> {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(EchoArgs));
        let db = hq_db::Database::open_memory().unwrap();
        let mut inner = serde_json::json!({});
        if let Some(id) = supplied {
            inner[hq_tools::harness_session::CALLER_SESSION_ARG] = id.into();
        }
        let call = serde_json::json!({"tool": "echo_args", "args": inner});
        let result = handle_call_as(
            &registry,
            call.as_object(),
            &db,
            None,
            Caller {
                session: attested,
                ..Caller::default()
            },
        )
        .await
        .unwrap();
        let text = serde_json::to_value(&result).unwrap()["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        let args: serde_json::Value = serde_json::from_str(&text).unwrap();
        hq_tools::harness_session::caller_session(&args).map(str::to_string)
    }

    #[tokio::test]
    async fn a_caller_cannot_name_its_own_session() {
        assert_eq!(caller_seen(Some("hs-victim"), None).await, None);
    }

    #[tokio::test]
    async fn the_attested_session_replaces_anything_the_caller_wrote() {
        assert_eq!(
            caller_seen(None, Some("hs-real")).await.as_deref(),
            Some("hs-real")
        );
        assert_eq!(
            caller_seen(Some("hs-victim"), Some("hs-real"))
                .await
                .as_deref(),
            Some("hs-real")
        );
    }

    /// Everything a launched helper's own token can call, spelled out. Adding a tool to
    /// `session_allowlist()` widens what every helper holds, a strict one included, so it fails here
    /// until whoever adds it has read this list and changed it on purpose.
    #[test]
    fn the_whole_of_what_a_helper_can_call_is_pinned() {
        let mut have: Vec<&str> = session_allowlist().to_vec();
        have.sort_unstable();
        let mut want = vec![
            "agent_delegate",
            "session_message_send",
            "command_request",
            "context_find",
            "context_expand",
            "context_note_write",
            "context_orient",
            "context_read",
            "context_related",
            "context_search",
            "harness_session_events",
            "harness_session_logs",
            "harness_session_pr_checks",
            "harness_session_publish",
            "harness_session_request_merge",
            "harness_session_status",
            "harness_session_subscribe",
            "harness_session_unsubscribe",
            "harness_session_wait",
            // Reviewed: only the sites the owner lent this helper on a card, in tabs it opened.
            "helper_browser",
            // Reviewed: a browser HQ runs, empty, on the addresses one owner's card named. It names a
            // login and never gets one.
            "test_browser",
            // Reviewed: the shared list of one app test. It records what testers found and starts
            // nothing: the browser is `test_browser`, with its own card.
            "app_test",
            // Reviewed: puts text on the owner's Send page for them to copy. It reads nothing back
            // and nothing reaches a clipboard without the owner's press.
            "send_to_devices",
            // Reviewed: reaches only the part a helper holds a lease on, in a note HQ opened.
            "office_part",
            // Reviewed: the owner's keys and sign-ins. One card per item before the first look, and
            // every change is refused (`tests/lockbox_from_outside.rs`).
            "github",
            // Reviewed: reads one goal and posts evidence on its board. Starting, widening and
            // closing a goal are the owner's taps.
            "goal_get",
            "goal_post",
            "google",
            "lockbox",
            "lockbox_call",
            // Reviewed: files one masked card for the owner and answers with names only. It has no
            // field for a value, never replaces an item, and the owner types into their own route.
            "lockbox_request",
            // Reviewed: says where a credential stands in one file, never the value, and moves it to the
            // Lockbox only on the owner's signed card for that file, value, account and site.
            "lockbox_from_file",
            // Reviewed: the owner's screens. Nothing is seen or touched before a card that names the
            // helper, one screen for thirty minutes (`hq_tools::computer_screen::OutsideScreenTool`).
            "computer_screen",
            "report_blocked",
            "report_done",
            "report_review",
            "sandbox_denials",
            "sandbox_request",
            "task_comment_add",
            "task_comment_list",
            "task_get",
            "task_heartbeat",
            "task_history",
            // Reviewed: a job's checkpoint and result on a task the helper holds. Recording a fact,
            // setting or cancelling a job is refused to a helper. It asks before every call.
            "task_job",
            "task_list",
            "task_release",
            // Reviewed: read-only, and a helper sees only the tasks it may read. It asks first.
            "task_unblocks",
            "team_roster",
            // Reviewed: reads the role catalogue and scores a plan; starts and writes nothing.
            "team_template",
            // Reviewed: one-line claims other helpers read as claims; writes no note or code,
            // holds no secret, and only the owner can remove another's.
            "trail_marks",
        ];
        want.sort_unstable();
        assert_eq!(
            have, want,
            "a helper's tool list changed: review what it now reaches, then update this list"
        );
        // Whatever the list becomes, none of the owner's wider surfaces is on it.
        for family in [
            "gws",
            "browser",
            "web_",
            "bash",
            "shell",
            "vault_",
            "config_",
            "publish_artifact",
            "artifact",
            "google_",
        ] {
            assert!(
                session_allowlist()
                    .iter()
                    .all(|t| !t.starts_with(family) || *t == "harness_session_publish"),
                "{family}"
            );
        }
    }

    #[test]
    fn a_session_token_reaches_task_threads_and_nothing_wider() {
        for denied in [
            "config_edit",
            "vault_read",
            "vault_write_note",
            "harness_session_spawn",
            "hq_ask",
        ] {
            assert!(!session_allowlist().contains(&denied), "{denied}");
        }
        assert!(
            session_allowlist().contains(&"report_blocked"),
            "a helper must be able to say it is stuck"
        );
        assert!(session_allowlist().contains(&"task_comment_add"));
        assert!(session_allowlist().contains(&"context_read"));
        assert!(
            session_allowlist().contains(&"context_note_write"),
            "a helper must be able to put its result in a note beside the ones its task names"
        );
        assert!(session_allowlist().contains(&"harness_session_request_merge"));
        assert!(
            session_allowlist().contains(&"sandbox_request"),
            "a helper must be able to ask for the access its sandbox denies"
        );
    }

    #[test]
    fn a_helper_is_told_which_tools_it_has_and_which_it_does_not() {
        let text = session_scope_instructions();
        // Every tool the guide tells it to call is one its token opens ...
        for tool in [
            "task_comment_add",
            "task_get",
            "task_heartbeat",
            "task_history",
            "context_orient",
            "context_search",
            "context_read",
            "context_note_write",
            "sandbox_denials",
            "sandbox_request",
            "report_blocked",
            "command_request",
            "report_done",
            "harness_session_publish",
            "harness_session_pr_checks",
            "harness_session_request_merge",
        ] {
            assert!(text.contains(tool), "{tool}");
            assert!(
                session_allowlist().contains(&tool),
                "{tool} is not open to a helper"
            );
        }
        // ... and the ones it is told to leave alone are not.
        for tool in ["task_update", "task_claim", "vault_read"] {
            assert!(text.contains(tool), "{tool}");
            assert!(!session_allowlist().contains(&tool), "{tool}");
        }
    }

    /// The tools the supervisor answers for a helper without a dialog are tools its own token
    /// may call, and none of the ones that push work out.
    #[test]
    fn the_tools_answered_without_a_dialog_are_on_the_session_list() {
        for tool in hq_tool_api::traits::names(Trait::OwnToolNoAsk) {
            assert!(session_allowlist().contains(tool), "{tool}");
        }
        for tool in [
            "harness_session_publish",
            "harness_session_request_merge",
            "agent_delegate",
        ] {
            assert!(!traits::has(tool, Trait::OwnToolNoAsk), "{tool} still asks");
        }
    }
}
