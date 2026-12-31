//! The groups, in the order the chat lists them.

use std::sync::Arc;

use hq_tool_api::registry::HqTool;
use hq_tools::connected_work;
use hq_tools::lockbox::door::Door;
use hq_tools_coding::coding;
use hq_tools_coding::file_edit::{FileHistory, FileStateCache};
use hq_tools_web::{imagegen, remote_mcp, web};

use crate::hands::Hands;
use crate::keeper::AtTheDoor;
use crate::{Surface, Surfaces, ToolServices, ToolSpec};

type Tools = Vec<Box<dyn HqTool>>;

const fn spec(id: &'static str, surfaces: Surfaces, build: fn(&ToolServices) -> Tools) -> ToolSpec {
    ToolSpec {
        id,
        surfaces,
        needs_db: false,
        gated: false,
        build,
    }
}

impl ToolSpec {
    const fn db(mut self) -> Self {
        self.needs_db = true;
        self
    }
    const fn gated(mut self) -> Self {
        self.gated = true;
        self
    }
}

pub(crate) const CATALOGUE: &[ToolSpec] = &[
    // Notes, memory and the knowledge graph.
    spec("vault", Surfaces::Both, vault),
    spec("context", Surfaces::Mcp, context).db(),
    spec("convert", Surfaces::Both, convert),
    spec("look_at_image", Surfaces::Chat, look_at_image),
    spec("pdf_form", Surfaces::Chat, pdf_form),
    spec("office", Surfaces::Both, office),
    // HQ's own chat only: it reads the vault and saves with the owner's Google sign-in.
    spec("drive_save", Surfaces::Chat, drive_save),
    spec("canvas", Surfaces::Both, canvas),
    spec("prose_lint", Surfaces::Both, prose_lint),
    spec("brand", Surfaces::Both, brand),
    // Sessions, hosts and helpers.
    spec("session_history", Surfaces::Both, session_history).db(),
    spec("topics", Surfaces::Chat, topics).db(),
    spec("split_work", Surfaces::Chat, split_work).db(),
    spec("topic_read", Surfaces::Mcp, topic_read).db(),
    spec("self_update", Surfaces::Both, self_update).db(),
    spec("harness_session", Surfaces::Both, harness_session).db(),
    spec("host", Surfaces::Both, host).db(),
    spec("night", Surfaces::Chat, night).db(),
    spec("diagnose", Surfaces::Both, diagnose).db(),
    spec("approvals_census", Surfaces::Mcp, approvals_census).db(),
    // A connected app's own requests for the owner's yes.
    spec("own_approvals", Surfaces::Mcp, own_approvals).db(),
    // Outside agents only: HQ's own chat has its own `run_steps` (`hq-agent`).
    spec("run_steps", Surfaces::Mcp, run_steps),
    spec("trace", Surfaces::Mcp, trace).db(),
    spec("egress_report", Surfaces::Both, egress_report).db(),
    spec("browser", Surfaces::Chat, browser).db(),
    spec("computer_screen", Surfaces::Chat, computer_screen),
    // The same screen for outside agents, who ask the owner with a card of their own.
    spec("outside_screen", Surfaces::Mcp, outside_screen).db(),
    // Outside agents only: HQ's own chat runs commands with `host_run`.
    spec("work_pass", Surfaces::Mcp, work_pass).db(),
    spec("full_pass", Surfaces::Chat, full_pass).db(),
    spec("outside_full_pass", Surfaces::Mcp, outside_full_pass).db(),
    spec("desk_terminal", Surfaces::Chat, desk_terminal).db(),
    spec(
        "outside_desk_terminal",
        Surfaces::Mcp,
        outside_desk_terminal,
    )
    .db(),
    spec("helper_browser", Surfaces::Mcp, helper_browser),
    spec("test_browser", Surfaces::Mcp, test_browser).db(),
    spec("app_test", Surfaces::Both, app_test).db(),
    spec("lockbox_request", Surfaces::Mcp, lockbox_request).db(),
    spec("lockbox_from_file", Surfaces::Both, lockbox_from_file).db(),
    spec("background_turns", Surfaces::Both, background_turns).db(),
    spec("subagent_runs", Surfaces::Both, subagent_runs).db(),
    spec("watches", Surfaces::Chat, watches).db(),
    spec("tasks", Surfaces::Both, tasks).db(),
    spec("presence", Surfaces::Mcp, presence).db(),
    spec("explain", Surfaces::Mcp, explain).db(),
    spec("a2a", Surfaces::Mcp, a2a).db(),
    spec("ask", Surfaces::Mcp, ask).db(),
    // Skills, agents and the owner's own settings.
    spec("skills", Surfaces::Both, skills),
    spec("agents", Surfaces::Mcp, agents),
    spec("task_lifecycle", Surfaces::Both, task_lifecycle).gated(),
    spec("slash_commands", Surfaces::Both, slash_commands),
    spec("config_edit", Surfaces::Both, config_edit).gated(),
    spec("model_control", Surfaces::Chat, model_control).gated(),
    spec("settings_show", Surfaces::Chat, settings_show).gated(),
    spec("routines", Surfaces::Chat, routines).db().gated(),
    spec("watcher", Surfaces::Chat, watcher).db(),
    // The outside world.
    spec("remote_mcp", Surfaces::Both, remote_mcp_tools),
    spec("web", Surfaces::Mcp, web_tools),
    spec("imagegen", Surfaces::Mcp, image_gen),
    #[cfg(feature = "gws")]
    spec("google_workspace", Surfaces::Mcp, google_workspace),
    spec("github", Surfaces::Both, github),
    spec("lockbox", Surfaces::Both, lockbox),
    spec("advisor", Surfaces::Chat, advisor).db(),
    // The machine.
    spec("coding", Surfaces::Both, coding_files),
    spec("git", Surfaces::Both, git),
    spec("system_info", Surfaces::Both, system_info),
    // Talking to the owner.
    spec("notify", Surfaces::Both, notify).db(),
    spec("wake", Surfaces::Both, wake).db(),
    spec("handoff", Surfaces::Both, handoff).db(),
    spec("inbox_clear", Surfaces::Both, inbox_clear).db(),
    spec("epic_plan", Surfaces::Both, epic_plan).db(),
    spec("goals", Surfaces::Both, goals).db(),
    spec("identity_note", Surfaces::Mcp, identity_note).db(),
    spec("reminders", Surfaces::Both, reminders).db(),
    spec("shortcuts", Surfaces::Both, shortcuts).db(),
];

fn vault(s: &ToolServices) -> Tools {
    let mut tools =
        hq_tools::vault_reorg::create_vault_tools_with_reorg(s.vault_path.clone(), s.db.clone());
    tools.extend(hq_tools::vault_bulk::create_vault_bulk_tools(
        &s.vault_path,
        s.db.clone(),
    ));
    // The owner's own web chat may read its own thread's messages through `context_packet`.
    if let (Surface::Chat, Some(thread), Some(vault)) = (s.surface, s.web_thread(), s.vault.clone())
    {
        tools.retain(|t| t.name() != "context_packet");
        tools.push(Box::new(
            hq_tools::vault::ContextPacketTool::new(vault, s.db.clone())
                .with_chat_thread(thread)
                .with_query_embedder(hq_tools::vault::configured_query_embedder()),
        ));
    }
    tools
}

fn context(s: &ToolServices) -> Tools {
    match s.vault.clone() {
        Some(vault) => hq_tools::context_gateway::create_context_tools(vault, s.db()),
        None => Vec::new(),
    }
}

fn convert(s: &ToolServices) -> Tools {
    hq_tools::convert::create_convert_tools(s.vault_path.clone())
}

/// Show the model a picture from the vault (a rendered slide, a screenshot). Chat only: a
/// connector or helper over MCP has no way to be shown the picture.
fn look_at_image(s: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::look_at_image::LookAtImageTool::new(
        s.vault_path.clone(),
    ))]
}

/// The owner's computers' screens, to see and to click and type on. Chat only: it shows pictures,
/// and nothing outside the owner's own chat may drive their computer.
fn computer_screen(_: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::computer_screen::ComputerScreenTool)]
}

fn desk_terminal(s: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::desk_terminal::DeskTerminalTool::chat(
        s.db(),
    ))]
}

fn outside_desk_terminal(s: &ToolServices) -> Tools {
    vec![Box::new(
        hq_tools::desk_terminal::DeskTerminalTool::outside(s.db()),
    )]
}

fn full_pass(s: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::full_pass::FullPassTool::chat(s.db()))]
}

fn outside_full_pass(s: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::full_pass::FullPassTool::outside(s.db()))]
}

fn work_pass(s: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::work_pass::WorkPassTool::new(s.db()))]
}

fn outside_screen(s: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::computer_screen::OutsideScreenTool::new(
        s.db(),
    ))]
}

/// Fill and sign PDF forms. Chat only: a connector or helper over MCP never writes on a form in
/// the owner's name. `pdf_sign` needs the database, where the saved signature is.
fn pdf_form(s: &ToolServices) -> Tools {
    hq_tools::pdf_form::create_pdf_form_tools(s.vault_path.clone(), s.db.clone())
}

fn office(s: &ToolServices) -> Tools {
    #[cfg(feature = "suite")]
    {
        if s.surface == Surface::Mcp {
            // A helper's `office_part picture` reads the file through the host that runs it.
            hq_tool_api::office::set_picture_source(
                s.db.clone()
                    .map(hq_tools::harness_session::pictures::picture_source),
            );
        }
        hq_tools_office::create_office_tools(
            s.vault_path.clone(),
            hq_tools::provenance::office_seam(s.db.as_ref(), &s.vault_path),
        )
    }
    #[cfg(not(feature = "suite"))]
    {
        let _ = s;
        Vec::new()
    }
}

fn drive_save(s: &ToolServices) -> Tools {
    #[cfg(feature = "suite")]
    {
        vec![Box::new(hq_tools::google::save::DriveSaveTool::new(
            s.vault_path.clone(),
            Box::new(hq_tools_office::author::OfficeExportTool::new(
                s.vault_path.clone(),
            )),
        ))]
    }
    #[cfg(not(feature = "suite"))]
    {
        let _ = s;
        Vec::new()
    }
}

fn canvas(s: &ToolServices) -> Tools {
    hq_tools_canvas::create_canvas_tools(
        s.vault_path.clone(),
        hq_tools::provenance::office_seam(s.db.as_ref(), &s.vault_path),
    )
}

fn prose_lint(_: &ToolServices) -> Tools {
    hq_tools::prose_lint::create_prose_lint_tools()
}

fn brand(s: &ToolServices) -> Tools {
    hq_tools::brand::create_brand_tools(s.vault_path.clone())
}

fn session_history(s: &ToolServices) -> Tools {
    let db = s.db();
    // Fold blocks and spill notes name these tools. They read every thread.
    let mut tools: Tools = vec![
        Box::new(hq_tools::session_search::SessionSearchTool::in_chat(
            db.clone(),
            s.web_thread(),
        )),
        Box::new(hq_tools::session_search::HistoryRestoreTool::new(
            db.clone(),
        )),
    ];
    if s.surface == Surface::Chat {
        tools.push(Box::new(hq_tools::chat_scrub::ChatScrubSecretTool::new(
            db.clone(),
        )));
        tools.push(Box::new(hq_tools::spill::ToolOutputReadTool::new(
            s.vault_path.clone(),
        )));
    }
    tools
}

/// Opens one topic of the main chat, and tidies them when asked. Only while Topics is on, so a
/// phone that never turned it on pays nothing for it.
fn topics(s: &ToolServices) -> Tools {
    let db = s.db();
    let on = s.config.is_some_and(|c| c.topics.enabled);
    if !hq_db::owner_prefs::topics_on(&db, on) {
        return Vec::new();
    }
    let mut tools = topic_read(s);
    tools.push(Box::new(hq_tools::topic_manage::TopicManageTool::new(
        db.clone(),
    )));
    if let Some(main) = typed_in_main(s, &db) {
        tools.push(Box::new(hq_tools::send_to_topic::SendToTopicTool::new(
            db,
            main,
            hq_tools::send_to_topic::shared_sender_cell(),
        )));
    }
    tools
}

/// Jobs beside the chat are started only from a turn the owner typed in the main chat, so a job
/// cannot split again.
fn split_work(s: &ToolServices) -> Tools {
    let Some(main) = typed_in_main(s, &s.db()) else {
        return Vec::new();
    };
    vec![Box::new(hq_tools::split_work::SplitWorkTool::new(
        main,
        hq_tools::split_work::shared_starter_cell(),
    ))]
}

/// The main chat's id, when this is a turn the owner typed there. A topic chat, a helper, a
/// routine and another program's question do not pass work to a topic or start a job.
fn typed_in_main(s: &ToolServices, db: &hq_db::Database) -> Option<String> {
    let chat = s.chat.as_ref()?;
    if chat.provenance != hq_core::self_management::Provenance::OwnerTyped {
        return None;
    }
    let identity = chat.identity.as_ref()?;
    let thread =
        hq_tools::reminders::tools::ReminderOrigin::from_identity(db, identity).thread_id?;
    db.with_conn(|c| Ok(hq_db::chat::find_main_thread(c)?.map(|t| t.thread_id)))
        .ok()
        .flatten()
        .filter(|main| *main == thread)
}

/// Reading a topic is also for outside agents (changing topics stays with the owner's chat). The
/// server lists it always and the tool itself says when Topics is off.
fn topic_read(s: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::topic_read::TopicReadTool::new(s.db()))]
}

/// Self-update lifecycle: branch, test and reinstall of HQ's own binary.
fn self_update(s: &ToolServices) -> Tools {
    match s.config.filter(|c| c.self_update.enabled) {
        Some(cfg) => hq_tools::self_update::create_self_update_tools(cfg, s.db()),
        None => Vec::new(),
    }
}

/// Tools that answer only a session HQ launched: they read the caller from what the MCP gateway
/// attests, which HQ's own chat never carries, so there every call is refused. A small model that
/// is shown them calls them.
const LAUNCHED_SESSION_ONLY: &[&str] = &[
    "command_request",
    "harness_session_pr_checks",
    "harness_session_publish",
    "harness_session_request_merge",
    "report_blocked",
    "report_done",
    "report_review",
    "sandbox_denials",
    "sandbox_request",
];

fn harness_session(s: &ToolServices) -> Tools {
    let db = s.db();
    let chat = s
        .identity()
        .and_then(|identity| crate::chat::watching_chat(identity, &db));
    let mut tools = hq_tools::harness_session::tools::create_harness_session_tools(db, chat);
    if s.surface == Surface::Chat {
        hq_tools::a2a::install_delegation();
        tools.retain(|tool| !LAUNCHED_SESSION_ONLY.contains(&tool.name()));
    }
    tools
}

fn host(s: &ToolServices) -> Tools {
    let mut tools = hq_tools::host_overview::create_host_tools_in_chat(s.db(), s.web_thread());
    tools.push(Box::new(hq_tools::host_file::HostFileTool::new(
        s.vault_path.clone(),
    )));
    tools
}

/// What is in HQ's way and the route past it: a read from stored facts.
fn diagnose(s: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::diagnose::DiagnoseTool::new(s.db()))]
}

/// Can HQ be left running tonight: a read from stored facts, chat only.
fn night(s: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::night::NightReadyTool::new(s.db()))]
}

fn run_steps(_: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::run_steps::RunStepsTool)]
}

/// What asked the owner and how much, counts only: over MCP, so a helper or the CLI can read it.
fn approvals_census(s: &ToolServices) -> Tools {
    vec![Box::new(
        hq_tools::approvals_census::ApprovalsCensusTool::new(s.db()),
    )]
}

fn own_approvals(s: &ToolServices) -> Tools {
    use hq_tools::own_approvals as own;
    vec![
        Box::new(own::ApprovalStatusTool::new(s.db())),
        Box::new(own::ApprovalWithdrawTool::new(s.db())),
        Box::new(own::ApprovalRunTool),
    ]
}

/// What agents did, from the append-only ledger: over MCP, on the owner's full key.
fn trace(s: &ToolServices) -> Tools {
    vec![
        Box::new(hq_tools::trace::TraceTool::new(s.db())),
        Box::new(hq_tools::trace_export::TraceExportTool::new(
            s.db(),
            s.vault_path.clone(),
        )),
    ]
}

/// What left this machine, to whom, and what the folder rules held back.
fn egress_report(s: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::egress_report::EgressReportTool::new(
        s.db(),
    ))]
}

/// The owner's own Chrome: native chat only, never the MCP registry, where any local client
/// could read their logged-in pages outside a chat's taint tracking.
fn browser(_: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::browser::BrowserTool::new())]
}

/// The sites the owner lent a helper. Over MCP, where it answers only a helper's own session:
/// the gateway names the caller, and the computer holds the lend.
fn helper_browser(_: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::browser::HelperBrowserTool::new())]
}

/// A browser HQ runs for a test, for helpers and outside agents. HQ's own chat has `e2e`.
fn test_browser(s: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::e2e::TestBrowserTool::new(s.db()))]
}

/// "Test this app": the shared list several testers of one app work from.
fn app_test(s: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::app_test::AppTestTool::new(
        s.db(),
        s.vault_path.clone(),
    ))]
}

/// A card for the owner to put a login or key in the Lockbox, for helpers and outside agents. HQ's
/// own chat has `secret_request`. It files into the web server's own store, and refuses without one.
fn lockbox_request(s: &ToolServices) -> Tools {
    vec![Box::new(
        hq_tools::lockbox::request::LockboxRequestTool::new(s.db(), s.secret_intake.clone()),
    )]
}

/// A login or key in a file on one of the owner's computers, moved to the Lockbox on their card.
fn lockbox_from_file(s: &ToolServices) -> Tools {
    let tool = hq_tools::credential_move::LockboxFromFileTool::new;
    let for_chat = hq_tools::credential_move::LockboxFromFileTool::for_chat;
    vec![Box::new(match s.surface {
        Surface::Chat => for_chat(s.db()),
        Surface::Mcp => tool(s.db()),
    })]
}

fn watch_origin(s: &ToolServices) -> Option<hq_tools::background_turns::WatchOrigin> {
    s.identity()
        .and_then(hq_tools::background_turns::WatchOrigin::from_identity)
}

fn background_turns(s: &ToolServices) -> Tools {
    // MCP callers hold an owner's key, so they look across every chat.
    hq_tools::background_turns::create_background_turn_tools(s.db(), watch_origin(s))
}

fn subagent_runs(s: &ToolServices) -> Tools {
    // A session with no chat (CLI, proxy) sees only unrouted runs, never another chat's. An MCP
    // caller looks across every chat.
    let origin = match s.surface {
        Surface::Mcp => None,
        Surface::Chat => Some(
            s.identity()
                .and_then(crate::chat::run_origin)
                .unwrap_or_else(hq_db::subagent_runs::Origin::unrouted),
        ),
    };
    hq_tools::subagent_runs::create_subagent_run_tools(s.db(), origin)
}

/// `watch_create` and its pair run a model turn on a timer and answer a Telegram or Discord chat,
/// so only those chats have them. Elsewhere they could only fail, and `watcher` answers.
fn watches(s: &ToolServices) -> Tools {
    match watch_origin(s) {
        Some(origin) => hq_tools::background_turns::create_watch_tools(s.db(), Some(origin)),
        None => Vec::new(),
    }
}

fn tasks(s: &ToolServices) -> Tools {
    match s.vault.clone() {
        Some(vault) => hq_tools::tasks::create_task_tools_from_config(
            s.vault_path.clone(),
            vault,
            s.db(),
            // A task made in a work stream is linked to, and reports to, the main chat.
            s.web_thread().map(|thread| {
                s.db()
                    .with_conn(|c| hq_db::streams::home_of(c, &thread))
                    .unwrap_or(thread)
            }),
        ),
        None => Vec::new(),
    }
}

fn presence(s: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::presence::PresenceTool::new(s.db()))]
}

/// The debug call that says why a tool is or is not available to a caller.
fn explain(s: &ToolServices) -> Tools {
    match s.vault.clone() {
        Some(vault) => vec![Box::new(crate::explain::ExplainTool::new(
            vault,
            s.db(),
            s.config,
        ))],
        None => Vec::new(),
    }
}

fn a2a(s: &ToolServices) -> Tools {
    hq_tools::a2a::create_a2a_tools(s.db())
}

fn ask(s: &ToolServices) -> Tools {
    hq_tools::ask::create_ask_tools(s.db())
}

/// `load_skill` for every session, `skill_manage` so it can fix a skill it used, and over MCP
/// `list_skills`. The prompt's skill catalog tells the agent to call `load_skill`.
fn skills(s: &ToolServices) -> Tools {
    let write_approval = s.config.is_some_and(|c| c.governance.skills_write_approval);
    let load: Box<dyn HqTool> = match s.db.clone() {
        Some(db) => Box::new(hq_tools::skills::LoadSkillTool::with_telemetry(
            s.skills_dir.clone(),
            db,
            s.session_id.clone(),
        )),
        None => Box::new(hq_tools::skills::LoadSkillTool::new(s.skills_dir.clone())),
    };
    let mut manage =
        hq_tools::skill_manage_tool::SkillManageTool::new(s.skills_dir.clone(), write_approval);
    if let Some(db) = s.db.clone() {
        manage = manage.with_ask(db);
    }
    let mut tools: Tools = Vec::new();
    if s.surface == Surface::Mcp {
        tools.push(Box::new(hq_tools::skills::ListSkillsTool::new(
            s.skills_dir.clone(),
        )));
    }
    tools.push(load);
    tools.push(Box::new(manage));
    tools
}

fn agents(s: &ToolServices) -> Tools {
    vec![
        Box::new(hq_tools::agents::ListAgentsTool::new(s.agents_dir.clone())),
        Box::new(hq_tools::agents::LoadAgentTool::new(s.agents_dir.clone())),
    ]
}

/// The owner's chat can switch on how HQ closes tasks. The tool writes only after the owner
/// approves that exact call, so a sub-agent or an unattended turn does not even list it.
fn task_lifecycle(_: &ToolServices) -> Tools {
    vec![Box::new(
        hq_tools::task_lifecycle_settings::TaskLifecycleSetTool,
    )]
}

/// Custom slash commands: lets the agent create, list and delete the `_commands/*.md` templates
/// the terminal's `/name` dispatch reads.
fn slash_commands(s: &ToolServices) -> Tools {
    vec![Box::new(
        hq_tools::slash_commands::SlashCommandManageTool::new(s.vault_path.clone()),
    )]
}

/// Settings (`get` is free, `set` runs only on a call the owner approved) and, in the chat,
/// remote MCP servers: the same rule, and the same card for each change.
fn config_edit(s: &ToolServices) -> Tools {
    match s.surface {
        Surface::Mcp => vec![Box::new(hq_tools::config_edit::ConfigEditTool)],
        Surface::Chat => hq_tools::config_edit::create_config_edit_tools(),
    }
}

fn model_control(_: &ToolServices) -> Tools {
    hq_tools::model_control::create_model_tools()
}

fn settings_show(_: &ToolServices) -> Tools {
    hq_tools::settings_show::create_settings_show_tools()
}

fn routines(s: &ToolServices) -> Tools {
    let thread = s.identity().and_then(|id| {
        hq_tools::reminders::tools::ReminderOrigin::from_identity(&s.db(), id).thread_id
    });
    hq_tools::routines::create_routine_tools(s.db(), s.vault_path.clone(), thread)
}

/// `watcher`: waits for a page, mail, a computer, a note or the phone, with no model call.
fn watcher(s: &ToolServices) -> Tools {
    let senses = hq_tools::watcher::senses(
        std::sync::Arc::new(web::WatchReach),
        crate::watch_apps(s.vault_path.clone()),
        s.vault_path.clone(),
    );
    hq_tools::watcher::create_watcher_tools(s.db(), senses, s.web_thread())
}

/// Remote MCP servers from `remote_mcp:`. The guardian drops the ones marked
/// `live_user_turn_only` from unattended sessions.
fn remote_mcp_tools(s: &ToolServices) -> Tools {
    let Some(config) = s.config else {
        return Vec::new();
    };
    let remotes = hq_db::bridge_setup::resolve_remote_mcp(config);
    let keeper: Option<Arc<dyn remote_mcp::Keeper>> = match lockbox_door(s) {
        Door::Chat => None,
        door => Some(Arc::new(AtTheDoor(door))),
    };
    for server in &remotes {
        connected_work::set_vault(&server.name, &s.vault_path);
    }
    let around = Arc::new(Hands(connected_work::Around {
        vault: s.vault_path.clone(),
        db: s.db.clone(),
    }));
    let mut tools = remote_mcp::create_remote_mcp_tools(
        &remotes,
        config.governance.remote_mcp_ask,
        keeper,
        Some(around),
    );
    // Only where there is something connected, so an install without any carries no extra tool.
    if !tools.is_empty()
        && let Some(db) = s.db.clone()
    {
        tools.push(Box::new(connected_work::sent::SentLogTool { db }));
    }
    tools
}

/// `web_search`: SearxNG when configured, then the built-in keyless engines, then Brave. The chat
/// has its own native pair, which `hq-agent` wires beside its shell and file tools.
fn web_tools(s: &ToolServices) -> Tools {
    let (searxng_url, brave_api_key, native) = s
        .config
        .map(|c| {
            (
                c.searxng_url.clone(),
                c.brave_api_key.clone(),
                c.web_search_native,
            )
        })
        .unwrap_or((None, None, true));
    vec![
        Box::new(web::WebSearchHqTool::new(
            searxng_url,
            brave_api_key,
            native,
        )),
        Box::new(web::WebFetchHqTool::new(Some(web::Keeper::new(
            s.vault_path.clone(),
            s.db.clone()
                .map(|db| hq_tools::provenance::import_recorder(db, s.vault_path.clone())),
        )))),
    ]
}

fn image_gen(s: &ToolServices) -> Tools {
    let key = s.config.and_then(|c| c.openrouter_api_key.clone());
    vec![Box::new(imagegen::ImageGenTool::new(
        s.vault_path.clone(),
        key,
    ))]
}

#[cfg(feature = "gws")]
fn google_workspace(_: &ToolServices) -> Tools {
    vec![Box::new(hq_tools::gws::GoogleWorkspaceTool::new())]
}

/// GitHub without a shell: reads for every session, and `github_write` for the repositories the
/// owner listed.
fn github(s: &ToolServices) -> Tools {
    let repos = s
        .config
        .map(|c| c.github_write.repos.clone())
        .unwrap_or_default();
    let mut tools = hq_tools::github::create_github_tools(&repos);
    tools.push(Box::new(hq_tools::github::device_run::DeviceRunTool::new(
        s.vault_path.clone(),
        repos,
    )));
    tools
}

fn lockbox_door(s: &ToolServices) -> Door {
    match s.surface {
        Surface::Chat => Door::Chat,
        Surface::Mcp => Door::Mcp(s.db()),
    }
}

/// The owner's keys, by name. HQ's own chat uses them as it is; whoever comes in over MCP needs the
/// owner's permission for each one (`lockbox::door`).
fn lockbox(s: &ToolServices) -> Tools {
    let door = lockbox_door(s);
    vec![
        Box::new(hq_tools::google::GoogleTool::new(
            s.vault_path.clone(),
            door.clone(),
        )),
        Box::new(hq_tools::github_user::api_tool::GithubTool::new(
            door.clone(),
        )),
        Box::new(hq_tools::lockbox::LockboxTool { door: door.clone() }),
        Box::new(hq_tools::lockbox::LockboxCallTool { door }),
    ]
}

/// A second opinion from another model family, read from `advisor:` in the config.
fn advisor(s: &ToolServices) -> Tools {
    match s.config {
        Some(config) => hq_tools::advisor::create_advisor_tools(s.db(), config),
        None => Vec::new(),
    }
}

/// The multi-file edit, the todo list and, over MCP, directory listing and session listing. The
/// chat shares one file-state cache between these and its own read, write and edit tools.
fn coding_files(s: &ToolServices) -> Tools {
    let (cache, history) = match &s.file_state {
        Some(state) => (state.cache.clone(), state.history.clone()),
        None => (
            FileStateCache::new(),
            FileHistory::new(50, 10 * 1024 * 1024),
        ),
    };
    let mut tools: Tools = vec![
        Box::new(coding::BatchEditTool::new(cache, history)),
        Box::new(coding::TodoWriteTool::new(coding::TodoStore::new())),
    ];
    if s.surface == Surface::Mcp {
        tools.push(Box::new(coding::ListDirTool));
        tools.push(Box::new(coding::SessionListTool));
    }
    tools
}

fn git(_: &ToolServices) -> Tools {
    vec![
        Box::new(coding::GitStatusTool),
        Box::new(coding::GitDiffTool),
        Box::new(coding::GitLogTool),
        Box::new(coding::GitCommitTool),
        Box::new(coding::GitPrTool),
    ]
}

fn system_info(s: &ToolServices) -> Tools {
    hq_tools::system_info::create_system_info_tools(s.vault_path.clone())
}

fn notify(s: &ToolServices) -> Tools {
    let mut tools = hq_tools::notify::create_notify_tools(s.db(), s.vault_path.clone(), s.config);
    tools.push(Box::new(hq_tools::send_to_devices::SendToDevicesTool::new(
        s.db(),
        lockbox_door(s),
    )));
    tools
}

fn wake(s: &ToolServices) -> Tools {
    hq_tools::wake::create_wake_tools(s.db(), s.web_thread())
}

/// Finished non-code work waits for the owner's one tap. The tool only stages.
fn handoff(s: &ToolServices) -> Tools {
    hq_tools::handoff::create_handoff_tools(s.db(), s.vault_path.clone())
}

fn inbox_clear(s: &ToolServices) -> Tools {
    hq_tools::inbox_clear::create_inbox_clear_tools(s.db(), s.config)
}

/// "Build me X" as one plan: an initiative with slices, acceptance and waits. It starts nothing.
fn epic_plan(s: &ToolServices) -> Tools {
    hq_tools::epic_plan::create_epic_plan_tools(s.db())
}

/// The owner's goals: proposed here, started only by the owner's tap on the card.
fn goals(s: &ToolServices) -> Tools {
    hq_tools::goals::create_goal_tools(s.db(), s.vault_path.clone())
}

fn identity_note(s: &ToolServices) -> Tools {
    hq_tools::identity_note::create_identity_note_tools(s.vault_path.clone(), s.db())
}

/// Reminders ring the owner's phone. An MCP caller has no chat, so a reminder from there has no
/// thread.
fn reminders(s: &ToolServices) -> Tools {
    let db = s.db();
    let origin = s
        .identity()
        .map(|id| hq_tools::reminders::tools::ReminderOrigin::from_identity(&db, id));
    let limits = s.config.map(|c| c.reminders.clone()).unwrap_or_default();
    hq_tools::reminders::tools::create_remind_tools(db, s.vault_path.clone(), origin, &limits)
}

/// Lightweight wrappers for weak sessions, registered before the profile filter so they have
/// tools.
fn shortcuts(s: &ToolServices) -> Tools {
    hq_tools::shortcuts::create_shortcut_tools_in_chat(s.vault_path.clone(), s.db(), s.web_thread())
}
