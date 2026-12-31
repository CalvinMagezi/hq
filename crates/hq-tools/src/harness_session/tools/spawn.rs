//! Starting a session: the spawn tool and the folder checks it runs.

use anyhow::Result;
use async_trait::async_trait;
use hq_db::Database;
use serde_json::{Value, json};
use std::sync::Arc;

use super::registry;
use crate::harness_session::WatchingChat;
use crate::harness_session::unsandboxed;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::{arg_str, arg_str_list};

/// Where a tool-started session runs. An explicit folder that exists is used as given. A blank one,
/// or one the host does not have, falls back to a folder in that machine's HQ folder, which the
/// host creates; the deny and allow lists then judge the folder actually used.
pub(super) async fn choose_start_dir(
    host: &crate::agent_host::Host,
    requested: Option<&str>,
    cfg: &hq_core::config::HqConfig,
    host_name: &str,
    bound: crate::harness_session::CwdBound,
    names: (&str, &str),
    asker: &FolderAsker<'_>,
) -> Result<crate::harness_session::StartDir> {
    let (label, harness) = names;
    let granted;
    let agent_host = if bounded_by_folders(bound, &cfg.agent_host) {
        let mut folders = if bound == crate::harness_session::CwdBound::Connector {
            crate::harness_session::connector_folders(
                &cfg.agent_host,
                host_hq_folder(host).await.as_deref(),
            )
        } else {
            cfg.agent_host.clone()
        };
        let grants = crate::harness_session::folder_request::granted_folders(
            asker.db,
            host.name(),
            &asker.requester,
            requested,
        )?;
        folders.handoff_cwd_allow.extend(grants);
        granted = folders;
        &granted
    } else {
        &cfg.agent_host
    };
    // With no folder asked for, refused before the fallback folder is made for it.
    if bound == crate::harness_session::CwdBound::Connector && requested.is_none() {
        crate::harness_session::connector_may_spawn(&agent_host.handoff_cwd_allow)?;
    }
    let vault_guard = |p: &std::path::Path| {
        crate::harness_session::check_cwd_outside_vault(
            p,
            host_name,
            &agent_host.default_host,
            &cfg.vault_path,
        )
    };
    let checked = requested
        .map(|r| crate::harness_session::require_cwd_in(Some(r), agent_host, bound))
        .transpose();
    let wanted = match checked {
        Ok(wanted) => wanted,
        Err(e) => {
            let Some(outside) = e.downcast_ref::<crate::harness_session::OutsideAllowedFolders>()
            else {
                return Err(e);
            };
            // A folder that could never be granted is refused, not asked for.
            vault_guard(&outside.cwd)?;
            let folder = outside.cwd.clone();
            // One of the owner's own work folders: HQ starts the helper there without a card
            // (`agent_host.autonomy.silent_spawn`). Never the vault, never a folder that is not
            // inside a project root by name, and the sandbox still applies to the helper.
            if crate::harness_session::autonomy::trusted_start(&cfg.agent_host, &folder) {
                tracing::info!(
                    folder = %folder.display(),
                    host = host_name,
                    "autonomy: helper started in a work folder without asking"
                );
                Some(folder)
            } else {
                Some(await_folder_approval(host, &folder, &cfg.agent_host, bound, asker).await?)
            }
        }
    };
    // A folder that is not allowed is refused whether or not it exists, never quietly swapped.
    if let Some(path) = &wanted {
        vault_guard(path)?;
    }
    if let Some(path) = wanted
        .as_ref()
        .filter(|p| host.dir_exists(p) != Some(false))
    {
        return Ok(crate::harness_session::StartDir {
            path: path.clone(),
            note: None,
        });
    }
    let (h, w, l, k) = (host.clone(), wanted, label.to_string(), harness.to_string());
    let fallback = tokio::task::spawn_blocking(move || {
        crate::harness_session::workspace_start_dir(&*h, w.as_deref(), &l, &k)
    })
    .await??;
    crate::harness_session::require_cwd_in(
        Some(&fallback.path.to_string_lossy()),
        agent_host,
        bound,
    )?;
    vault_guard(&fallback.path)?;
    Ok(fallback)
}

/// Asks the owner for a folder the caller may not use yet, and waits a while for the answer, so
/// a quick approval starts the session in this same call. Until they approve, the call fails with
/// a block that says nothing started; a decline fails at once.
async fn await_folder_approval(
    host: &crate::agent_host::Host,
    folder: &std::path::Path,
    agent_host: &hq_core::config::AgentHostConfig,
    bound: crate::harness_session::CwdBound,
    asker: &FolderAsker<'_>,
) -> Result<std::path::PathBuf> {
    use crate::harness_session::folder_request::{self as requests, Answer, AwaitingApproval};
    let host_name = host.name();
    let asked = requests::ask_owner(asker.db, host_name, &asker.requester, folder);
    if asked.downcast_ref::<AwaitingApproval>().is_none() {
        // Declined, too many waiting, or a folder that cannot be shown to the owner.
        return Err(asked);
    }
    let budget = requests::answer_wait(agent_host);
    let started = std::time::Instant::now();
    match requests::wait_for_answer(asker.db, host_name, &asker.requester, folder, budget).await {
        Answer::Approved => {
            let shown = folder.to_string_lossy().into_owned();
            let mut folders = agent_host.clone();
            if bound == crate::harness_session::CwdBound::Connector {
                folders = crate::harness_session::connector_folders(
                    agent_host,
                    host_hq_folder(host).await.as_deref(),
                );
            }
            folders.handoff_cwd_allow.extend(requests::granted_folders(
                asker.db,
                host_name,
                &asker.requester,
                Some(&shown),
            )?);
            crate::harness_session::require_cwd_in(Some(&shown), &folders, bound)
        }
        Answer::Declined => Err(requests::ask_owner(
            asker.db,
            host_name,
            &asker.requester,
            folder,
        )),
        Answer::Waiting => Err(requests::still_waiting(
            folder,
            host_name,
            started.elapsed(),
        )),
    }
}

/// What a refused folder needs to ask the owner for it.
pub(super) struct FolderAsker<'a> {
    pub(super) db: &'a hq_db::Database,
    requester: String,
}

impl<'a> FolderAsker<'a> {
    pub(super) fn of(db: &'a hq_db::Database, args: &Value) -> Self {
        let requester = crate::harness_session::connector_label(args)
            .map(str::to_string)
            .unwrap_or_else(|| {
                crate::harness_session::folder_request::HANDOFF_REQUESTER.to_string()
            });
        Self { db, requester }
    }
}

/// Whether a caller is held to a folder list: a connector always, the handoff key only while
/// `handoff_cwd_allow` lists something (empty leaves that key unrestricted).
fn bounded_by_folders(
    bound: crate::harness_session::CwdBound,
    agent_host: &hq_core::config::AgentHostConfig,
) -> bool {
    match bound {
        crate::harness_session::CwdBound::Any => false,
        crate::harness_session::CwdBound::Connector => true,
        crate::harness_session::CwdBound::Handoff => agent_host
            .handoff_cwd_allow
            .iter()
            .any(|a| !a.trim().is_empty()),
    }
}

/// The host's own HQ folder as that machine resolves it, or `None` for a host without one.
async fn host_hq_folder(host: &crate::agent_host::Host) -> Option<String> {
    let h = host.clone();
    let workspace = tokio::task::spawn_blocking(move || h.workspace())
        .await
        .ok()?
        .ok()?;
    workspace["root"].as_str().map(str::to_string)
}

pub struct HarnessSessionSpawnTool {
    pub(super) db: Arc<Database>,
    pub(super) chat: Option<WatchingChat>,
}

#[async_trait]
impl HqTool for HarnessSessionSpawnTool {
    fn name(&self) -> &str {
        "harness_session_spawn"
    }

    /// Read by the phone's per-turn hint ranker, which loads this tool on request: the words a person asks with.
    fn search_hint(&self) -> Option<&str> {
        Some("Send a helper to fix a failing test, or start a coding agent on your computer")
    }
    fn description(&self) -> &str {
        "Spawn a long-lived interactive session for an agent, on this machine or a remote host such as the user's laptop (see host_list). General-purpose agents (hermes, openclaw) are full assistants: `purpose` monitor, research, review or general, never code. Returns a session_id for status/logs/wait/send/stop/resume. If the agent stops at a dialog the result carries the screen and no prompt is typed. Pass task_id to make an HQ task the durable record: the supervisor comments on it and moves its status (never to complete); a monitor or reviewer only comments. A helper reads vault notes itself, so never copy notes to a computer or check setup first: name the notes ([[Note title]]) or folder (Notebooks/Projects/Name/) in the task's title or description and pass task_id. claude-code, codex, opencode and github-copilot read them and save results as notes (ACP profiles need hq_mcp). Others, such as agy, get the named notes copied into their brief but cannot open a folder or save a note. Aliases: agy = antigravity."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "harness": { "type": "string", "description": format!("Optional. Omit it, or pass \"auto\", and HQ picks the agent: the first one in the owner's routing list for the purpose (agent_host.routing) that is installed, under its quota and not overloaded; the reply's `chosen` says which and why. Name one only when the owner asked for it. One of: {} (built-in harnesses plus any agent_host.harness_profiles). Coding agents: {}. General-purpose agents: {}.", crate::harness_session::spec::known_harnesses().join(", "), crate::harness_session::spec::names_in(crate::harness_session::HarnessCategory::Coding).join(", "), crate::harness_session::spec::names_in(crate::harness_session::HarnessCategory::GeneralPurpose).join(", ")) },
                "repo": { "type": "string", "description": "GitHub owner/name, for harness \"hq-edge\" (HQ's own coding harness: it clones the repository, edits it with one scoped coder loop, opens a pull request and fixes CI itself). Left out, it is read from the task or the prompt. Needs host \"local\" and a repository HQ may publish to." },
                "computer": { "type": "string", "description": "For \"hq-edge\": a paired computer (a host name) to run HQ's coder on, so it can build and test there. It uses HQ's own model and needs no coding agent or sign-in on that computer. Give `folder` too. Keep `host` out." },
                "folder": { "type": "string", "description": "With `computer`: the full path of a checkout of the repository on that computer." },
                "base": { "type": "string", "description": "For \"hq-edge\": the branch, tag or commit to start from, and merge back into. Left out, the default branch. Pass it whenever the work is about another branch." },
                "purpose": { "type": "string", "enum": ["code", "monitor", "research", "review", "general"], "description": "What the session is for. Default: code for a coding agent, general for a general-purpose agent. A general-purpose agent refuses code. monitor and review sessions never move their task's status." },
                "model": { "type": "string", "description": "Model for the agent's --model flag, such as sonnet or gpt-5.5. Omit for its own default. Refused, before anything starts, for an agent with no model flag. The result's `model` reports it." },
                "worktree": { "type": "object", "properties": { "branch": { "type": "string" }, "from": { "type": "string" }, "detached": { "type": "string" } }, "description": "Start in a git worktree of its own, under the host's HQ folder, so it never shares a working tree with another agent: {\"branch\": \"<name>\"} for a writer (made from the folder's current commit if it does not exist; refused while another worktree has it checked out), {\"detached\": \"<commit or ref>\"} for a reviewer. {\"branch\": \"<name>\", \"from\": \"<ref>\"} starts a new branch at that ref instead (ignored when the branch exists). A new worktree gets the gitignored files the repository's .worktreeinclude names (such as .env, node_modules), or the host's default.worktreeinclude when the repository has none, copied as copy-on-write clones, listed in the reply's worktree.copied. Removed at stop or exit unless it holds uncommitted changes or finished files git ignores; the branch keeps every commit." },
                "owns": { "type": "array", "items": { "type": "string" }, "description": "Paths, relative to cwd, this session writes to. A coding session in a folder another coding session already writes in is refused unless both own paths that do not overlap (no owns means the whole folder). Use a worktree instead when they would overlap." },
                "policy": { "type": "string", "description": "The command policy it runs under: builder or reviewer, one the owner configured under agent_host.command_policies, or none (every dialog goes to the owner). Default: builder for a coding session, reviewer for a review. A policy answers the dialogs it decides; see docs/AGENT_SESSIONS.md." },
                "team": { "type": "string", "description": "A root session id: the new session joins that session's team as a worker under it, with the team's roster, messages between members, stop-with-root and limits. For the owner, a web chat and a claude.ai connection (on a team it started); an agent inside a session uses agent_delegate. A reviewer joining a team observes its running coding sessions unless observe names others." },
                "observe": { "type": "array", "items": { "type": "string" }, "description": "Session ids a monitor or reviewer watches (at most 10; needs task_id). When one finishes a turn, blocks or exits, this session gets a message on its task thread, typed in when it is next idle." },
                "prompt": { "type": "string", "description": "Initial prompt typed into the session after it starts, with goal and done_criteria after it" },
                "skills": { "type": "array", "items": { "type": "string" }, "description": "Names of HQ skills (list_skills) whose text is added to the first prompt, at most 3. A helper cannot load skills itself." },
                "host": { "type": "string", "description": "Leave it out: HQ picks a computer with room, so several starts spread out. Name one only for that computer's own files, sign-ins or devices. Work in a folder moves only with a worktree." },
                "needs": { "type": "array", "items": { "type": "string", "enum": hq_core::machine_facts::KNOWN_PROGRAMS }, "description": "Programs the work has to run, such as cargo, node or docker: only a computer that has them is used. Pass it for builds and tests." },
                "cwd": { "type": "string", "description": "Project directory on that host. Optional: when omitted, or when the folder does not exist there, the session starts in a folder inside that machine's own HQ folder (Documents/HQ), created if needed. A home or root directory is refused. A claude.ai connector (and the handoff key while agent_host.handoff_cwd_allow lists anything) may use only the host's HQ folder, that list and folders the owner approved. Asking for any other folder sends the owner an approval request and this call waits up to 30 seconds for their answer: it starts the session if they approve, and otherwise fails with BLOCKED and starts nothing. Tell the user you are waiting, then call again with the same arguments. Never start elsewhere and cd into it." },
                "label": { "type": "string", "description": "Short human label, e.g. 'auth-refactor'", "default": "" },
                "task_id": { "type": "string", "description": "HQ task (id or display id such as FR-053) this session works on. Must exist and not be complete. Its title and description become the goal when `goal` is omitted." },
                "weight": { "type": "string", "enum": ["light", "standard", "heavy"], "description": "Optional, only when harness is left out or auto: how demanding the work is. HQ picks the agent in plain code, so this is the one thing worth saying: light for a quick errand, a small fix or watching, heavy for a large or risky change. Leave it out when unsure; HQ then judges from the brief and the paths it owns." },
                "goal": { "type": "string", "description": "What the session should accomplish. A session on a task takes the task as its goal and its acceptance criteria (or a standard definition of done) when you give none, and a session with no task takes your first message, so HQ drives it either way. Give both for a tighter bar." },
                "done_criteria": { "type": "string", "description": "Observable conditions that show the goal is met, e.g. a named test passing." },
                "job_card": { "type": "boolean", "description": "Start the helper under this chat's job card (see job_card): it runs under the strict sandbox with no credentials, can reach the package registries, writes only in the card's folder (pass it as cwd), works on the card's one branch in a worktree of its own, and its publish to the card's repository and branch needs no further yes. Everything else still asks. Refused when the chat has no card in force, when the card's helpers were all started, or with policy or sandbox set." },
                "sandbox": { "type": "string", "enum": ["on", "off", "none"], "description": "Leave it out for the normal sandbox. \"off\" asks the owner to start this helper without its sandbox (it can then use the owner's saved logins such as az, gh and ssh, and any network host; HQ's own files stay walled). \"none\" is a second, wider level with no sandbox at all, which also lets the helper read HQ's own tokens, ~/.hq and the vault database; use it only when the owner asked for it or \"off\" failed because the work needs those, and say so in sandbox_reason. Use either only when the work is blocked by the sandbox and a sandbox_request would not do, never on your own initiative for a task that can run sandboxed. It always waits for the owner's approval of exactly this call, which only the owner's own chat can get: Drive, a watch, a helper or a team cannot, and a helper this one starts is sandboxed as usual. One exception: on a computer the owner listed in agent_host.unsandboxed.trusted_hosts, a connector may pass \"none\" with no card (name the computer in host). It needs harness (not auto), sandbox_reason and a command policy, runs in a git worktree of its own unless you name one, and ends after a few hours." },
                "sandbox_reason": { "type": "string", "description": "With sandbox off: one plain line (at most 300 characters) saying what the helper needs that its sandbox blocks. The owner reads it on the approval card as your words." },
                "from_session": { "type": "string", "description": "Set this to your own HQ session id (the HQ_SESSION_ID environment variable) when you run inside a session HQ launched. The new session then joins your team as your worker: it gets a sub-task under your task, runs in your folder and host, reports back to you when it finishes, stops when you stop, and counts against the team's limits. cwd, host and task_id are then ignored." }
            },
            "required": []
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    async fn validate(&self, args: &Value) -> hq_core::types::ValidationResult {
        // Before any card: a start that could never run is not put to the owner.
        let cfg = crate::harness_session::agent_host_config();
        hq_core::types::ValidationResult::unless(unsandboxed::refusal(args, &cfg))
    }
    async fn cannot_run_now(&self, args: &Value) -> Option<String> {
        // Only a start that asks the owner, and only when it names its computer: with none named HQ
        // picks one that can take it.
        let host = arg_str(args, "host");
        if !unsandboxed::requested(args) || host.is_empty() {
            return None;
        }
        crate::host_ready::blocked(&host, crate::host_ready::Needs::Unlocked).await
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        // Kept as asked: a start that finds every slot taken is run again from these words.
        let asked = args.clone();
        let thread = self.chat.as_ref().map(|c| c.thread.as_str());
        self.run(args)
            .await
            .map_err(|e| crate::harness_session::helper_wait::queue(&self.db, thread, &asked, e))
    }
}

/// Starts a session nobody watches: no chat, no card and no driver, so whoever calls this also
/// looks after the session and stops it. Only for a schedule the owner switched on with a card
/// ([`crate::night_tests`]), never for a model's call. It passes every check a start passes.
pub async fn start_unwatched(db: Arc<Database>, args: Value) -> Result<Value> {
    HarnessSessionSpawnTool { db, chat: None }.run(args).await
}

/// Runs a start that waited in line for a slot, as `chat`. It passes every check a start passes.
pub(in crate::harness_session) async fn run_waiting_start(
    db: Arc<Database>,
    chat: crate::harness_session::WatchingChat,
    args: Value,
) -> Result<Value> {
    let tool = HarnessSessionSpawnTool {
        db,
        chat: Some(chat),
    };
    tool.run(args).await
}

impl HarnessSessionSpawnTool {
    async fn run(&self, mut args: Value) -> Result<Value> {
        if crate::harness_session::job_card::requested(&args) {
            let (card, branch) = crate::harness_session::job_card::admit(
                &self.db,
                &args,
                chrono::Utc::now().timestamp(),
            )?;
            // The card's one branch and one computer, whatever the call said.
            args["worktree"] = json!({ "branch": branch });
            args["host"] = json!(card.host);
            return crate::harness_session::job_card::scoped(card.id, self.start(args)).await;
        }
        if !unsandboxed::requested(&args) {
            return self.start(args).await;
        }
        // The same refusals again, for a caller that did not pass through `validate`, and the
        // approval itself: nothing starts unsandboxed on a model's say-so.
        let cfg = hq_core::config::HqConfig::load_cached()?;
        if let Some(why) = unsandboxed::refusal(&args, &cfg.agent_host) {
            anyhow::bail!(why);
        }
        let approved = unsandboxed::authorised(&args);
        if !approved && !unsandboxed::trusted(&args, &cfg.agent_host) {
            anyhow::bail!(
                "Starting a helper without its sandbox needs the owner's approval of exactly this call, which only the owner's own chat in its normal permission mode can get. Nothing started. Start it with its sandbox, or ask the owner."
            );
        }
        let args_word = arg_str(&args, unsandboxed::ARG).trim().to_ascii_lowercase();
        let level = unsandboxed::level(&args).unwrap_or(crate::agent_host::Lift::Wide);
        let grant = unsandboxed::Grant {
            approval: hq_core::approval_key::args_digest(&args),
            reason: arg_str(&args, unsandboxed::REASON_ARG).trim().to_string(),
            asked_by: self.chat.as_ref().map(|c| c.thread.clone()),
            lifetime_secs: match level {
                _ if !approved => unsandboxed::trusted_lifetime_secs(),
                crate::agent_host::Lift::Wide => cfg.agent_host.unsandboxed.lifetime_secs(),
                crate::agent_host::Lift::Full => cfg.agent_host.unsandboxed.full_lifetime_secs(),
            },
            on_trust: !approved,
            level,
        };
        let lifetime = grant.lifetime_secs;
        let mut report = unsandboxed::scoped(grant, self.start(args)).await?;
        report["sandbox"] = json!(args_word);
        report["unsandboxed_for_secs"] = json!(lifetime);
        Ok(report)
    }
}

impl HarnessSessionSpawnTool {
    /// Everything a start does once it is allowed to run.
    async fn start(&self, args: Value) -> Result<Value> {
        // Several computers paired and none named: the placement score picks one (and a start that
        // fits nowhere waits). Never for a delegation, which stays on its lead's computer.
        // `_placing` counts this start toward its computer until its session is recorded.
        let (args, placed, _placing) = match crate::harness_session::delegating_session(&args) {
            Some(_) => (args, None, None),
            None => crate::harness_session::placement_apply::place_start(&self.db, args).await?,
        };
        if let Some(from) = crate::harness_session::delegating_session(&args) {
            // Only an agent inside a session delegates; a chat starting sessions keeps its own
            // checks and caps below.
            if self.chat.is_some() {
                anyhow::bail!(
                    "from_session is for an agent running inside an HQ session; a chat starts sessions without it"
                );
            }
            return self.delegate_claimed(from, &args).await;
        }
        let mut harness = arg_str(&args, "harness");
        // `computer` asks for HQ's own coder there; another agent's computer is its `host`.
        let elsewhere = !arg_str(&args, "computer").is_empty();
        if harness
            .trim()
            .eq_ignore_ascii_case(crate::harness_session::edge::HARNESS)
            || (elsewhere && crate::harness_session::choose::is_auto(&harness))
        {
            return self.start_edge(&args).await;
        }
        if elsewhere {
            anyhow::bail!(
                "`computer` is for HQ's own coder (harness \"hq-edge\"); choose another agent's computer with `host`"
            );
        }
        let mut chosen = None;
        let mut review_profile = None;
        if crate::harness_session::choose::is_auto(&harness) {
            let (pick, profile) = self.choose_for(&args).await?;
            review_profile = profile;
            if pick.harness == crate::harness_session::edge::HARNESS {
                // Every computer's coding lane was out: HQ's own edge worker takes it, on host
                // `local`, for the repository the start targets.
                return self.start_edge_fallback(&args, pick).await;
            }
            harness = pick.harness.clone();
            chosen = Some(pick);
        }
        let prompt = crate::harness_session::brief::typed_by_spawn(&args);
        let label = arg_str(&args, "label");
        let host = arg_str(&args, "host");
        let task_id = arg_str(&args, "task_id");
        let (goal, done) = (arg_str(&args, "goal"), arg_str(&args, "done_criteria"));
        let purpose = crate::harness_session::Purpose::parse_opt(
            args.get("purpose").and_then(Value::as_str),
        )?;
        let mut observe = arg_str_list(&args, "observe");
        // Joining a remote client's team: checked and held so two starts cannot both pass
        // the team's limits.
        let _joining = match crate::harness_session::team::parse(&args) {
            Some(_) => Some(crate::session_policy::DELEGATION_LOCK.lock().await),
            None => None,
        };
        let team = match crate::harness_session::team::parse(&args) {
            Some(root) => Some(crate::harness_session::team::join(&self.db, &args, &root)?),
            None => None,
        };
        // A reviewer in a team watches the team's writers unless it names its own.
        if let Some((root, _)) = &team
            && purpose == Some(crate::harness_session::Purpose::Review)
            && observe.is_empty()
            && !task_id.trim().is_empty()
        {
            observe = crate::harness_session::team::writers(&self.db, root);
        }
        crate::harness_session::subscribe::check_spawn_observe(&self.db, &args, &observe)?;
        let off = unsandboxed::requested(&args);
        // A helper on a trusted computer works where any helper would: no copy is forced on it.
        let on_trust = off
            && hq_core::config::HqConfig::load_cached()
                .is_ok_and(|c| unsandboxed::trusted(&args, &c.agent_host));
        // An unsandboxed helper works in a copy of the repository unless the caller named one.
        // If the folder is not a repository the start fails rather than editing it in place.
        let worktree = match crate::harness_session::checkout::parse_worktree(&args)? {
            None if off && !on_trust => Some(crate::agent_host::WorktreeBase::Branch {
                name: unsandboxed::default_branch(),
                from: None,
            }),
            other => other,
        };
        let owns = crate::harness_session::checkout::parse_owns(&args)?;
        let policy = crate::harness_session::policy::parse(&args);
        let model = arg_str(&args, "model");
        let model = Some(model.trim()).filter(|m| !m.is_empty());
        // Before a start folder is chosen or made, so a refused model leaves nothing behind.
        crate::harness_session::spec::resolve(&harness)?.with_model(model)?;
        let cfg = hq_core::config::HqConfig::load_cached()?;
        // A helper cannot load HQ's skills, so the ones the chat names go into its first prompt.
        // Not for a connector: that would read the owner's skills through a helper.
        if !arg_str_list(&args, "skills").is_empty()
            && !matches!(
                crate::harness_session::CwdBound::of(&args),
                crate::harness_session::CwdBound::Any
            )
        {
            anyhow::bail!(
                "only the owner's own chat can give a helper skills; put what it needs in the prompt"
            );
        }
        let prompt = format!(
            "{prompt}{}",
            crate::skill_model::helper_brief::block(
                &hq_core::skills_dir(&cfg.vault_path),
                &arg_str_list(&args, "skills"),
            )?
        );
        // Started while the owner was in a topic: what that topic holds (name, where it stands, its
        // open tasks, reminders and notes) goes in as background. Not for a connector, which is
        // not the owner's own chat, and never the owner's messages.
        let prompt = match self.chat.as_ref() {
            Some(chat)
                if hq_db::owner_prefs::topics_on(
                    &self.db,
                    hq_core::config::HqConfig::load_cached()
                        .map(|c| c.topics.enabled)
                        .unwrap_or(false),
                ) && matches!(
                    crate::harness_session::CwdBound::of(&args),
                    crate::harness_session::CwdBound::Any
                ) =>
            {
                match self
                    .db
                    .with_conn(|c| hq_db::topics::card::for_helper(c, &chat.thread))
                {
                    Ok(Some(block)) if !prompt.is_empty() => format!("{prompt}\n\n{block}"),
                    _ => prompt,
                }
            }
            _ => prompt,
        };
        if self.chat.as_ref().is_some_and(|c| c.driver_turn) {
            anyhow::bail!("a driver turn cannot start sessions; tell the user what you need");
        }
        let origin = crate::harness_session::call_origin(self.chat.as_ref(), &args);
        crate::harness_session::check_origin_cap(&self.db, origin)?;
        let host_handle = crate::agent_host::host(Some(host.as_str()).filter(|h| !h.is_empty()))?;
        let requested = args
            .get("cwd")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|c| !c.is_empty());
        let bound = crate::harness_session::CwdBound::of(&args);
        let asker = FolderAsker::of(&self.db, &args);
        let start = choose_start_dir(
            &host_handle,
            requested,
            &cfg,
            &host,
            bound,
            (&label, &harness),
            &asker,
        )
        .await?;
        // A start that joins no team claims a slot here, after any folder approval, and keeps
        // it only until the session row is written, so a waiting approval never blocks others.
        let slot = match &team {
            None => Some(crate::harness_session::spawn_limits::reserve_for(
                &self.db,
                &cfg.agent_host.spawn_limits,
                &cfg.budgets,
                &harness,
                chrono::Utc::now().timestamp(),
                Some(&args),
            )?),
            Some(_) => None,
        };
        let plan = crate::harness_session::quota_gate::Plan::with_extra(
            &self.db,
            &cfg,
            host_handle.name(),
            &harness,
            chrono::Utc::now(),
            chosen.as_ref().map_or(&[][..], |c| &c.then),
        );
        // The owner approved this agent by name (sandbox off, or the tainted-launch card): never
        // another lane in its place, not even one picked because this one is at its quota.
        let card_named_agent =
            crate::harness_session::tainted_launch::authorised(&args) && chosen.is_none();
        let pinned = off || card_named_agent;
        let first_lane = match pinned {
            true => plan.chain[0].clone(),
            false => plan.chain[plan.begin].clone(),
        };
        // The folder a try starts in and the note about it. A remote host cannot be asked whether
        // a folder exists; its launch error says so, and nothing was started, so the one retry is
        // in the machine's own HQ folder.
        let folder = std::sync::Mutex::new((start.path.clone(), start.note));
        let attempt = {
            let (this, cfg, host, harness, label) = (self, &cfg, &host, &harness, &label);
            let (prompt, task_id, goal, done) = (&prompt, &task_id, &goal, &done);
            let (observe, owns, worktree, policy, team) =
                (&observe, &owns, &worktree, &policy, &team);
            let (host_handle, asker, folder) = (&host_handle, &asker, &folder);
            // Defined here so it names the borrowed copies above, not the originals.
            macro_rules! launch {
                ($cwd:expr, $lane:expr) => {
                    crate::harness_session::SpawnRequest {
                        origin: Some(origin),
                        host: Some(host.as_str()).filter(|h| !h.is_empty()),
                        harness: $lane,
                        prompt: Some(prompt.as_str()).filter(|p| !p.is_empty()),
                        cwd: $cwd,
                        label: &label,
                        mission_id: Some(task_id.as_str()).filter(|t| !t.is_empty()),
                        watch: self.chat.as_ref().map(|c| c.new_watch()),
                        parent: team.as_ref().map(|(root, depth)| (root.as_str(), *depth)),
                        goal: crate::harness_session::GoalText {
                            goal: Some(goal.as_str()).filter(|g| !g.is_empty()),
                            done_criteria: Some(done.as_str()).filter(|d| !d.is_empty()),
                        },
                        purpose,
                        observe: &observe,
                        model,
                        worktree: worktree.clone(),
                        owns: &owns,
                        policy: policy.as_deref(),
                    }
                };
            }
            move |lane: String| async move {
                let lane = &lane;
                let path = folder.lock().unwrap_or_else(|e| e.into_inner()).0.clone();
                let report = crate::harness_session::spawn_on(
                    &this.db,
                    host_handle.clone(),
                    launch!(&path, lane),
                )
                .await;
                let retry = report
                    .as_ref()
                    .err()
                    .is_some_and(crate::harness_session::is_missing_dir_error)
                    && folder.lock().unwrap_or_else(|e| e.into_inner()).1.is_none();
                let (true, Some(asked)) = (retry, requested) else {
                    return crate::harness_session::lane_walk::Try::from(report);
                };
                let fallback = match choose_start_dir(
                    host_handle,
                    None,
                    cfg,
                    host,
                    bound,
                    (label, harness),
                    asker,
                )
                .await
                {
                    Ok(fallback) => fallback,
                    Err(e) => return crate::harness_session::lane_walk::Try::Failed(e),
                };
                let note = format!(
                    "{asked} does not exist on host '{}', so the session started in {} instead.",
                    host_handle.name(),
                    fallback.path.display()
                );
                *folder.lock().unwrap_or_else(|e| e.into_inner()) =
                    (fallback.path.clone(), Some(note));
                crate::harness_session::spawn_on(
                    &this.db,
                    host_handle.clone(),
                    launch!(&fallback.path, lane),
                )
                .await
                .into()
            }
        };
        // A lane skipped for its quota is a fallback too, whether or not the start then worked.
        let mut fell_back = plan
            .skipped_reason()
            .filter(|_| !pinned)
            .map(|why| json!({ "from": harness, "to": first_lane, "reason": why }));
        let mut started_lane = first_lane.clone();
        let report = if pinned {
            // The owner approved this agent; another lane's start would not be what they saw (the
            // tainted-launch card says whether it can be isolated, and another lane might not be).
            match attempt(first_lane.clone()).await {
                crate::harness_session::lane_walk::Try::Started(report) => Ok(report),
                crate::harness_session::lane_walk::Try::Failed(e) => {
                    crate::harness_session::lane_walk::rest_failed_lane(
                        &self.db,
                        host_handle.name(),
                        &first_lane,
                        &e.to_string(),
                        chosen.is_some(),
                    );
                    Err(e)
                }
                crate::harness_session::lane_walk::Try::Skipped(why) => Err(anyhow::anyhow!(why)),
            }
        } else {
            let open = plan.any_open();
            let lanes: Vec<String> = plan
                .chain
                .iter()
                .skip(plan.begin)
                .enumerate()
                .filter(|(at, lane)| *at == 0 || !(open && plan.is_blocked(lane)))
                .map(|(_, lane)| lane.clone())
                .collect();
            let walk = crate::harness_session::lane_walk::fall_through(
                &self.db,
                host_handle.name(),
                chosen.is_some(),
                lanes,
                attempt,
            )
            .await;
            let first_error = walk.passed_over.first().map(|(_, e)| e.to_string());
            match (walk.started, walk.stopped) {
                (Some((lane, report)), _) => {
                    if let Some(first) = first_error {
                        let why = match plan.skipped_reason() {
                            Some(quota) => format!("{quota}; {first_lane}: {first}"),
                            None => first,
                        };
                        fell_back = Some(json!({ "from": harness, "to": lane, "reason": why }));
                    }
                    started_lane = lane;
                    Ok(report)
                }
                (None, Some((_, e))) => Err(e),
                (None, None) => Err(walk
                    .passed_over
                    .into_iter()
                    .next()
                    .map(|(_, e)| e)
                    .unwrap_or_else(|| anyhow::anyhow!("no lane could start the session"))),
            }
        };
        let note = folder.into_inner().unwrap_or_else(|e| e.into_inner()).1;
        drop(slot);
        let mut report = report?;
        // A session added to a team (`team: <root>`) carries the team's id.
        if let (Some((root, _)), Some(id)) = (&team, report["session_id"].as_str())
            && let Some(team_id) = crate::harness_session::admit::join_team(&self.db, root, id)
        {
            report["team_id"] = json!(team_id);
        }
        if let Some(fell_back) = fell_back {
            report["fell_back"] = fell_back;
        }
        if let Some(warning) = plan.warning(&started_lane) {
            report["quota_warning"] = warning;
        }
        if let Some(placed) = placed {
            report["placed"] = placed;
        }
        if let Some(chosen) = &chosen {
            report["chosen"] = chosen.to_json();
            if let Some(profile) = &review_profile {
                report["chosen"]["reviewing"] = profile.to_json();
            }
        }
        self.note_review(&args, &report, review_profile.as_ref());
        if let Some(note) = note {
            report["cwd_note"] = json!(note);
        }
        crate::harness_session::tag_origin(&self.db, &report, origin);
        mark_native_spawn(&self.db, &report, &args);
        if !prompt.is_empty()
            && let Some(id) = report["session_id"].as_str()
        {
            let who = crate::harness_session::answer::Answerer::of(&args, self.chat.as_ref());
            crate::harness_session::turn_origin::note_prompt(id, who);
        }
        let brief = crate::harness_session::with_observed(
            crate::harness_session::connector_brief(&args, &["prompt", "goal", "done_criteria"]),
            &observe,
        );
        let cwd = report["cwd"].as_str().unwrap_or("unknown").to_string();
        crate::harness_session::notify_connector_start(&self.db, &args, &report, &brief, &cwd);
        if let Some(id) = report["session_id"].as_str()
            && crate::harness_session::wakes_chat(&self.db, self.chat.as_ref(), id)
        {
            report["next"] = serde_json::json!(crate::harness_session::WILL_WAKE);
        }
        Ok(report)
    }
}

fn is_review(args: &Value) -> bool {
    args.get("purpose").and_then(Value::as_str) == Some("review")
}

impl HarnessSessionSpawnTool {
    /// Checks `CwdBound` (deny list, handoff allowlist, connector fence) for an `hq-edge` start so
    /// a bounded caller cannot bypass its folder fence via `hq-edge` or `auto` fallback.
    async fn check_edge_cwd_bound(
        &self,
        cfg: &hq_core::config::HqConfig,
        args: &Value,
    ) -> Result<()> {
        let bound = crate::harness_session::CwdBound::of(args);
        let requested = args
            .get("cwd")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|c| !c.is_empty());
        match bound {
            crate::harness_session::CwdBound::Any => {
                if let Some(cwd) = requested {
                    crate::harness_session::require_cwd_in(Some(cwd), &cfg.agent_host, bound)?;
                }
                Ok(())
            }
            crate::harness_session::CwdBound::Handoff => {
                if let Some(cwd) = requested {
                    crate::harness_session::require_cwd_in(Some(cwd), &cfg.agent_host, bound)?;
                } else if bounded_by_folders(bound, &cfg.agent_host) {
                    anyhow::bail!(
                        "the handoff key is restricted to agent_host.handoff_cwd_allow; pass an allowed `cwd`"
                    );
                }
                Ok(())
            }
            crate::harness_session::CwdBound::Connector => {
                let local_root =
                    match crate::agent_host::host(Some(crate::harness_session::edge::HOST)) {
                        Ok(h) => host_hq_folder(&h).await,
                        Err(_) => None,
                    };
                let mut folders = crate::harness_session::connector_folders(
                    &cfg.agent_host,
                    local_root.as_deref(),
                );
                let asker = FolderAsker::of(&self.db, args);
                let grants = crate::harness_session::folder_request::granted_folders(
                    asker.db,
                    crate::harness_session::edge::HOST,
                    &asker.requester,
                    requested,
                )?;
                folders.handoff_cwd_allow.extend(grants);
                if requested.is_none() {
                    crate::harness_session::connector_may_spawn(&folders.handoff_cwd_allow)?;
                } else {
                    crate::harness_session::require_cwd_in(requested, &folders, bound)?;
                }
                Ok(())
            }
        }
    }

    /// `harness: "hq-edge"`: a native session, no host pane. It keeps the checks every start has
    /// (origin cap, `CwdBound`, `job_card`, `spawn_limits`, connector notice, chat watch) and the
    /// readable approval card the spawn call already carries.
    async fn start_edge(&self, args: &Value) -> Result<Value> {
        let cfg = hq_core::config::HqConfig::load_cached()?;
        self.start_edge_with(&cfg, args, None).await
    }

    async fn start_edge_with(
        &self,
        cfg: &hq_core::config::HqConfig,
        args: &Value,
        env_override: Option<crate::harness_session::edge::Env>,
    ) -> Result<Value> {
        if self.chat.as_ref().is_some_and(|c| c.driver_turn) {
            anyhow::bail!("a driver turn cannot start sessions; tell the user what you need");
        }
        let origin = crate::harness_session::call_origin(self.chat.as_ref(), args);
        crate::harness_session::check_origin_cap(&self.db, origin)?;
        self.check_edge_cwd_bound(cfg, args).await?;
        // A shell on another computer is for the owner's own chat and helpers it trusts with any
        // folder, never for a caller held to folders of this machine.
        if !arg_str(args, "computer").is_empty()
            && !matches!(
                crate::harness_session::CwdBound::of(args),
                crate::harness_session::CwdBound::Any
            )
        {
            anyhow::bail!("this caller may not run HQ's coder on another computer");
        }
        if let Some(card) = crate::harness_session::job_card::current_card(&self.db)
            && card.host != crate::harness_session::edge::HOST
        {
            anyhow::bail!(
                "the job card is for the computer {}, not {}",
                card.host,
                crate::harness_session::edge::HOST
            );
        }
        let slot = crate::harness_session::spawn_limits::reserve_for(
            &self.db,
            &cfg.agent_host.spawn_limits,
            &cfg.budgets,
            crate::harness_session::edge::HARNESS,
            chrono::Utc::now().timestamp(),
            Some(args),
        )?;
        // The native coder is a helper too: it counts toward the shared ceiling (`admit`).
        let helper_slot = crate::harness_session::admit::claim(
            &self.db,
            cfg.agent_host.live_helper_ceiling(),
            None,
        )?;
        let watch = self.chat.as_ref().map(|c| c.new_watch());
        let report = match env_override {
            Some(env) => {
                crate::harness_session::edge::spawn_with_watch(&self.db, args, env, watch).await
            }
            None => crate::harness_session::edge::spawn_watched(&self.db, args, watch).await,
        };
        drop(slot);
        drop(helper_slot);
        let mut report = report?;
        crate::harness_session::tag_origin(&self.db, &report, origin);
        mark_native_spawn(&self.db, &report, args);
        if self.chat.is_some()
            && let Some(id) = report["session_id"].as_str().map(str::to_string)
        {
            report = crate::harness_session::launch::with_watch_state(&self.db, &id, report);
        }
        let brief =
            crate::harness_session::connector_brief(args, &["prompt", "goal", "done_criteria"]);
        let cwd = report["repo"]
            .as_str()
            .map(|r| format!("edge:{r}"))
            .unwrap_or_else(|| "edge".to_string());
        crate::harness_session::notify_connector_start(&self.db, args, &report, &brief, &cwd);
        Ok(report)
    }
}

impl HarnessSessionSpawnTool {
    /// The agent for a start that named none (`agent_host.routing`); a reviewer avoids the agents
    /// of the sessions it observes. Runs synchronous host checks off the Tokio worker thread.
    ///
    /// A review the pipeline starts for a builder (`_hq_review_of`, set by the runtime and never by
    /// a model) also avoids the builder's own agent, and is routed by the code under review: the
    /// profile of the builder's diff is read on the computer that holds it. The profile comes back
    /// so the review can be recorded under its stacks.
    async fn choose_for(
        &self,
        args: &Value,
    ) -> Result<(
        crate::harness_session::choose::Choice,
        Option<crate::harness_session::review_profile::ReviewProfile>,
    )> {
        let cfg = hq_core::config::HqConfig::load_cached()?;
        let host = arg_str(args, "host");
        let host = crate::agent_host::host(Some(host.as_str()).filter(|h| !h.is_empty()))?;
        let purpose = crate::harness_session::Purpose::parse_opt(
            args.get("purpose").and_then(Value::as_str),
        )?;
        let mut avoid: Vec<String> = arg_str_list(args, "observe")
            .into_iter()
            .filter_map(|id| {
                self.db
                    .with_conn(move |c| registry::get(c, &id))
                    .ok()
                    .flatten()
            })
            .map(|row| row.harness)
            .collect();
        // Set by the goal loop, never by a model: agents that already failed at this step.
        avoid.extend(arg_str_list(args, "_hq_avoid"));
        let builder = (purpose == Some(crate::harness_session::Purpose::Review))
            .then(|| arg_str(args, crate::harness_session::review_profile::REVIEW_OF_ARG))
            .filter(|id| !id.is_empty());
        let target = crate::harness_session::edge::target_for(&self.db, args);
        // The chat's charter paces the allowance for this start (reserve, burst windows free).
        let charter = super::super::charter_pacing::for_call(&self.db, args);
        let pacing = charter.as_ref().map(|(p, _)| *p);
        let charter_id = charter.and_then(|(_, id)| id);
        // A charter says how many helpers run together: past it the start waits for one to finish.
        if let Some(id) = &charter_id
            && let Some(full) = super::super::charter_pacing::helpers_full(&self.db, id)
        {
            return Err(super::super::charter_pacing::queued(
                &self.db,
                &cfg,
                (
                    host.name(),
                    purpose.unwrap_or(crate::harness_session::Purpose::Code),
                ),
                id,
                full,
            ));
        }
        let (host_name, queue_cfg) = (host.name().to_string(), cfg.clone());
        let queue_purpose = purpose.unwrap_or(crate::harness_session::Purpose::Code);
        let args = args.clone();
        let db = self.db.clone();
        let routed = crate::agent_host::blocking(move || {
            let mut profile = None;
            if let Some(id) = &builder {
                if let Ok(Some(row)) = db.with_conn(|c| registry::get(c, id)) {
                    avoid.push(row.harness);
                }
                profile = db
                    .with_conn(|c| hq_db::session_checkouts::get(c, id))
                    .ok()
                    .flatten()
                    .and_then(|co| {
                        let dir = co.worktree.as_deref().unwrap_or(&co.folder);
                        crate::harness_session::review_profile::gather(
                            &*host,
                            dir,
                            co.start_head.as_deref()?,
                            co.last_head.as_deref()?,
                        )
                    });
            }
            let up = crate::harness_session::choose_edge::host_up(&*host);
            let mut work = crate::harness_session::weight::assess(
                &crate::harness_session::weight::Signals::from_args(
                    &args,
                    purpose,
                    profile.as_ref(),
                ),
            );
            work.pacing = pacing;
            if profile.is_some() {
                // A review never falls back to the edge worker, so it routes here directly.
                let ctx = crate::harness_session::choose::Context::load(
                    &db,
                    crate::harness_session::Purpose::Review,
                )
                .with_work(&cfg.agent_host, &work)
                .for_review_of(profile.clone());
                return crate::harness_session::choose::resolve_auto_with(
                    &db, &cfg, &*host, purpose, &avoid, None, &ctx,
                )
                .map(|c| (c, profile));
            }
            crate::harness_session::choose_edge::route_for(
                &db, &cfg, &*host, up, purpose, &avoid, &target, &work,
            )
            .map(|c| (c, None))
        })
        .await?;
        // Inside a charter, no lane with room is a queued start with a timed wake, not a question.
        match (routed, charter_id) {
            (Err(e), Some(id))
                if crate::harness_session::choose::is_lane_wait(&format!("{e:#}")) =>
            {
                Err(super::super::charter_pacing::queued(
                    &self.db,
                    &queue_cfg,
                    (&host_name, queue_purpose),
                    &id,
                    e,
                ))
            }
            (routed, _) => routed,
        }
    }

    /// Records a helper review the pipeline started, with the stacks of the code it reviews, so
    /// its verdict and the pull request's CI can later score the agent that ran it.
    fn note_review(
        &self,
        args: &Value,
        report: &Value,
        profile: Option<&crate::harness_session::review_profile::ReviewProfile>,
    ) {
        let builder = arg_str(args, crate::harness_session::review_profile::REVIEW_OF_ARG);
        let (Some(reviewer), Some(harness)) =
            (report["session_id"].as_str(), report["harness"].as_str())
        else {
            return;
        };
        if builder.is_empty() || !is_review(args) {
            return;
        }
        let tags = profile.map(|p| p.tags()).unwrap_or_default();
        let task = arg_str(args, "task_id");
        let now = chrono::Utc::now().timestamp();
        let _ = self.db.with_conn(|c| {
            hq_db::review_outcomes::open(
                c,
                &hq_db::review_outcomes::NewRun {
                    reviewer_session: reviewer,
                    builder_session: &builder,
                    task_key: Some(task.as_str()).filter(|t| !t.is_empty()),
                    harness,
                    stack_tags: &tags,
                    now,
                },
            )
        });
    }

    /// An `auto` start that fell back to `hq-edge`: starts it for the repository the router
    /// checked, and reports the fallback reason in `chosen`.
    async fn start_edge_fallback(
        &self,
        args: &Value,
        pick: crate::harness_session::choose::Choice,
    ) -> Result<Value> {
        if let Some(card) = crate::harness_session::job_card::current_card(&self.db)
            && card.host != crate::harness_session::edge::HOST
        {
            anyhow::bail!(
                "the job card is for the computer {}, not {}",
                card.host,
                crate::harness_session::edge::HOST
            );
        }
        let mut args = args.clone();
        if let Some(obj) = args.as_object_mut() {
            // hq-edge runs on host `local` only; the computer asked about is the one that failed.
            obj.remove("host");
            if arg_str(&Value::Object(obj.clone()), "repo").is_empty()
                && let Some(repo) =
                    crate::harness_session::edge::target_for(&self.db, &Value::Object(obj.clone()))
                        .repo
            {
                obj.insert("repo".into(), Value::String(repo));
            }
        }
        let mut report = self.start_edge(&args).await?;
        report["chosen"] = pick.to_json();
        Ok(report)
    }

    /// A spawn from a caller that says it runs inside session `from`. The claim is
    /// the caller's own word (the marker header or `from_session`), so the caller's
    /// own checks still apply: its origin cap, and its folder fence on the
    /// delegator's folder, where the worker will run. Only then does it become a
    /// delegation from that session.
    async fn delegate_claimed(&self, from: String, args: &Value) -> Result<Value> {
        // A worker joins its delegator's team and sees every member, more than the
        // handoff key may read itself, so that key cannot put one there.
        if crate::harness_session::CwdBound::of(args) == crate::harness_session::CwdBound::Handoff {
            anyhow::bail!(
                "the handoff key cannot start a worker in another session's team; start a session without from_session"
            );
        }
        let delegator = {
            let id = from.clone();
            self.db.with_conn(move |c| registry::get(c, &id))?
        }
        .filter(|row| row.status == registry::STATUS_RUNNING)
        .ok_or_else(|| anyhow::anyhow!("the delegating session is not running"))?;
        let origin = crate::harness_session::call_origin(None, args);
        crate::harness_session::check_origin_cap(&self.db, origin)?;
        let cfg = hq_core::config::HqConfig::load_cached()?;
        let host_handle = crate::agent_host::host(Some(delegator.host.as_str()))?;
        let start = choose_start_dir(
            &host_handle,
            Some(delegator.cwd.as_str()),
            &cfg,
            &delegator.host,
            crate::harness_session::CwdBound::of(args),
            (&arg_str(args, "label"), &delegator.harness),
            &FolderAsker::of(&self.db, args),
        )
        .await?;
        if start.path != std::path::Path::new(&delegator.cwd) {
            anyhow::bail!(
                "session {from}'s folder {} is not one this caller may start sessions in",
                delegator.cwd
            );
        }
        let report =
            super::super::delegator::delegate_from_spawn(self.db.clone(), from, args).await?;
        crate::harness_session::tag_origin(&self.db, &report, origin);
        mark_native_spawn(&self.db, &report, args);
        let brief =
            crate::harness_session::connector_brief(args, &["prompt", "goal", "done_criteria"]);
        crate::harness_session::notify_connector_start(
            &self.db,
            args,
            &report,
            &brief,
            &delegator.cwd,
        );
        Ok(report)
    }
}

#[cfg(test)]
mod unsandboxed_tests {
    use super::*;
    use hq_core::types::ValidationResult;

    fn tool() -> HarnessSessionSpawnTool {
        HarnessSessionSpawnTool {
            db: Arc::new(Database::open_memory().unwrap()),
            chat: None,
        }
    }

    fn off() -> Value {
        // The root folder is refused after every unsandboxed gate and before any host is asked,
        // so a call that passes them never launches anything on the machine running the test.
        json!({
            "harness": "claude-code", "cwd": "/", "sandbox": "off",
            "sandbox_reason": "az needs my saved login",
        })
    }

    fn approved(mut args: Value) -> Value {
        args[unsandboxed::MARKER_ARG] = json!(hq_core::approval_key::args_digest(&args));
        args
    }

    async fn error_of(args: Value) -> String {
        tool().execute(args).await.unwrap_err().to_string()
    }

    #[tokio::test]
    async fn nothing_starts_without_the_approval_marker_for_exactly_these_arguments() {
        let err = error_of(off()).await;
        assert!(err.contains("needs the owner's approval"), "{err}");
        let mut forged = off();
        forged[unsandboxed::MARKER_ARG] = json!("0".repeat(64));
        assert!(
            error_of(forged)
                .await
                .contains("needs the owner's approval")
        );
        // An approval of another call does not carry over to a changed one.
        let mut moved = approved(off());
        moved["cwd"] = json!("/work/other");
        assert!(error_of(moved).await.contains("needs the owner's approval"));
        // With its own approval it passes every gate and stops later, at the folder check.
        let err = error_of(approved(off())).await;
        assert!(err.contains("home or root directory"), "{err}");
        // A none level is a separate call: the off approval does not cover it.
        let mut none = approved(off());
        none["sandbox"] = json!("none");
        assert!(error_of(none).await.contains("needs the owner's approval"));
    }

    #[tokio::test]
    async fn a_marker_never_lets_a_helper_a_team_or_a_connector_ask_for_it() {
        for key in [
            "from_session",
            "_hq_caller_session",
            "_hq_connector",
            "_hq_handoff_scope",
            "team",
        ] {
            let mut a = off();
            a[key] = json!("x");
            let err = error_of(approved(a)).await;
            assert!(err.contains("normal sandbox"), "{key}: {err}");
        }
    }

    #[tokio::test]
    async fn validation_refuses_before_any_card_what_could_never_run() {
        let ok = |a: Value| async move { tool().validate(&a).await == ValidationResult::ok() };
        assert!(ok(json!({"harness": "claude-code"})).await);
        assert!(ok(json!({"harness": "claude-code", "sandbox": "on"})).await);
        assert!(ok(off()).await);
        let mut a = off();
        a.as_object_mut().unwrap().remove("sandbox_reason");
        assert!(!ok(a).await);
        let mut a = off();
        a["harness"] = json!("auto");
        assert!(!ok(a).await);
        let mut a = off();
        a["policy"] = json!("none");
        assert!(!ok(a).await);
        assert!(!ok(json!({"harness": "codex", "sandbox": "maybe"})).await);
    }
}

#[cfg(test)]
mod folder_bound_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A host that answers nothing: the folder checks never need it to.
    fn silent_host() -> (tempfile::TempDir, crate::agent_host::Host) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("host");
        std::fs::write(&path, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let host: crate::agent_host::Host = Arc::new(
            crate::agent_host::scripted::ScriptedHost::new(path).without_binary_preflight(),
        );
        (dir, host)
    }

    async fn start_in(
        db: &Database,
        cfg: &hq_core::config::HqConfig,
        folder: &str,
    ) -> Result<crate::harness_session::StartDir> {
        let (_dir, host) = silent_host();
        let args = json!({ crate::harness_session::CONNECTOR_ARG: "Claude" });
        choose_start_dir(
            &host,
            Some(folder),
            cfg,
            "laptop",
            crate::harness_session::CwdBound::Connector,
            ("demo", "claude-code"),
            &FolderAsker::of(db, &args),
        )
        .await
    }

    #[tokio::test(start_paused = true)]
    async fn a_connector_starts_a_helper_in_a_work_folder_with_no_card_and_asks_everywhere_else() {
        let db = Database::open_memory().unwrap();
        let mut cfg = hq_core::config::HqConfig::default();
        // A short answer wait: the cards in this test are never answered.
        cfg.agent_host.launch_bound_secs = hq_core::config::MAX_LAUNCH_BOUND_SECS;
        let work = "/Users/me/Documents/GitHub/hq-oss";

        let started = start_in(&db, &cfg, work).await.unwrap();
        assert_eq!(started.path, std::path::PathBuf::from(work));
        assert_eq!(
            hq_db::value_items::count_waiting_with_prefix(&db, "folder-grant:").unwrap(),
            0,
            "nobody was asked"
        );

        // A download is not a work folder: the owner gets the card, as before.
        let err = start_in(&db, &cfg, "/Users/me/Downloads/hq-oss")
            .await
            .err()
            .expect("a download folder asks");
        assert!(err.to_string().contains("BLOCKED"), "{err}");
        assert_eq!(
            hq_db::value_items::count_waiting_with_prefix(&db, "folder-grant:").unwrap(),
            1
        );

        // With the switch off the work folder asks too.
        let mut off = cfg.clone();
        off.agent_host.autonomy.silent_spawn = false;
        let err = start_in(&db, &off, work)
            .await
            .err()
            .expect("the switch off asks");
        assert!(err.to_string().contains("BLOCKED"), "{err}");
        assert_eq!(
            hq_db::value_items::count_waiting_with_prefix(&db, "folder-grant:").unwrap(),
            2
        );
    }

    #[test]
    fn the_handoff_key_with_an_empty_list_stays_unrestricted_and_a_connector_never_is() {
        let mut cfg = hq_core::config::AgentHostConfig::default();
        assert!(!bounded_by_folders(
            crate::harness_session::CwdBound::Handoff,
            &cfg
        ));
        assert!(!bounded_by_folders(
            crate::harness_session::CwdBound::Any,
            &cfg
        ));
        assert!(bounded_by_folders(
            crate::harness_session::CwdBound::Connector,
            &cfg
        ));
        cfg.handoff_cwd_allow = vec!["  ".into()];
        assert!(!bounded_by_folders(
            crate::harness_session::CwdBound::Handoff,
            &cfg
        ));
        cfg.handoff_cwd_allow = vec!["/srv/work".into()];
        assert!(bounded_by_folders(
            crate::harness_session::CwdBound::Handoff,
            &cfg
        ));
    }
}

/// Notes that one of HQ's own sessions asked for this start. A relay or sub-agent spawn has no
/// web chat, so its origin alone reads like an outside client's.
fn mark_native_spawn(db: &Database, report: &Value, args: &Value) {
    // The literal is `provenance::NATIVE_SESSION_ARG`, which this layer may not import.
    let native = args.get("_hq_native_session").is_some();
    let Some(id) = report["session_id"].as_str().filter(|_| native) else {
        return;
    };
    let kind = hq_db::harness_sessions_registry::EVENT_STARTED_BY_HQ;
    if let Err(e) =
        db.with_conn(|c| hq_db::harness_sessions_registry::record_event(c, id, kind, "hq", None))
    {
        tracing::warn!(session = id, error = %e, "could not record that HQ started a session");
    }
}

#[cfg(test)]
mod native_spawn_tests {
    use super::*;

    #[test]
    fn only_a_spawn_from_an_hq_session_is_marked() {
        use hq_db::harness_sessions_registry as registry;
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let new = registry::NewSession {
                id: "hs-a",
                harness: "claude-code",
                label: "worker",
                cwd: "/tmp",
                mission_id: None,
                placement: registry::Placement {
                    host: "local",
                    agent_name: "hs-a",
                    workspace_id: "w",
                    pane_id: "p",
                },
                purpose: None,
            };
            registry::insert(c, &new)
        })
        .unwrap();
        let report = serde_json::json!({"session_id": "hs-a"});
        let marked = || {
            db.with_conn(|c| registry::list_events(c, "hs-a", 10))
                .unwrap()
                .iter()
                .any(|e| e.kind == registry::EVENT_STARTED_BY_HQ)
        };
        mark_native_spawn(&db, &report, &serde_json::json!({}));
        assert!(!marked());
        let native = serde_json::json!({ "_hq_native_session": "s1" });
        mark_native_spawn(&db, &report, &native);
        assert!(marked());
    }
}

#[cfg(test)]
mod rest_tests {
    use super::*;
    use crate::harness_session::lane_walk::rest_failed_lane;

    #[test]
    fn a_start_refused_for_its_login_or_limit_rests_the_lane_but_a_full_host_does_not() {
        let db = Database::open_memory().unwrap();
        let now = chrono::Utc::now().timestamp();
        let resting = |lane: &str| {
            hq_db::lane_health::active_for(&db, "laptop", lane, now)
                .unwrap()
                .map(|c| c.kind)
        };
        rest_failed_lane(&db, "laptop", "codex", "Authentication required", true);
        rest_failed_lane(&db, "laptop", "cursor", "host: too many agents (128)", true);
        rest_failed_lane(&db, "laptop", "pi", "folder /x does not exist", true);
        rest_failed_lane(
            &db,
            "laptop",
            "gemini",
            "folder /repo/login-service does not exist",
            true,
        );
        assert_eq!(resting("gemini"), None);
        assert_eq!(resting("codex").as_deref(), Some("auth"));
        assert_eq!(resting("cursor"), None);
        assert_eq!(resting("pi"), None);
    }
}

#[cfg(test)]
mod edge_guard_tests {
    use super::*;

    fn edge_env() -> crate::harness_session::edge::Env {
        crate::harness_session::edge::Env {
            steps: Arc::new(crate::harness_session::edge::machine::Inert),
            allowed_repos: vec!["example/app".into()],
            limits: crate::harness_session::edge::machine::Limits::default(),
        }
    }

    fn spawn_tool(db: Arc<Database>) -> HarnessSessionSpawnTool {
        HarnessSessionSpawnTool { db, chat: None }
    }

    #[tokio::test]
    async fn start_edge_enforces_spawn_limits() {
        let db = Arc::new(Database::open_memory().unwrap());
        db.with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id: "hs-e0",
                    harness: crate::harness_session::edge::HARNESS,
                    label: "edge",
                    cwd: "edge-work/hs-e0",
                    mission_id: None,
                    placement: registry::Placement {
                        host: "local",
                        agent_name: "hs-e0",
                        workspace_id: "",
                        pane_id: "",
                    },
                    purpose: None,
                },
            )
        })
        .unwrap();
        let mut cfg = hq_core::config::HqConfig::default();
        cfg.agent_host
            .spawn_limits
            .max_live_per_harness
            .insert(crate::harness_session::edge::HARNESS.into(), 1);
        let tool = spawn_tool(db);
        let args = json!({ "repo": "example/app", "prompt": "fix tests" });
        let err = tool
            .start_edge_with(&cfg, &args, Some(edge_env()))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("hq-edge") || err.contains("live") || err.contains("limit"),
            "{err}"
        );
    }

    #[tokio::test]
    async fn start_edge_enforces_cwd_bound_for_handoff_and_connector() {
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = hq_core::config::HqConfig::default();
        cfg.agent_host.handoff_cwd_allow = vec!["/srv/work".into()];
        let tool = spawn_tool(db);

        // Handoff key with disallowed cwd is refused.
        let bad_handoff = json!({
            crate::harness_session::HANDOFF_SCOPE_ARG: true,
            "repo": "example/app",
            "prompt": "fix",
            "cwd": "/etc"
        });
        assert!(
            tool.start_edge_with(&cfg, &bad_handoff, Some(edge_env()))
                .await
                .is_err()
        );

        // Handoff key with allowlist set and no cwd is refused.
        let missing_cwd = json!({
            crate::harness_session::HANDOFF_SCOPE_ARG: true,
            "repo": "example/app",
            "prompt": "fix"
        });
        assert!(
            tool.start_edge_with(&cfg, &missing_cwd, Some(edge_env()))
                .await
                .is_err()
        );

        // Connector with disallowed cwd is refused.
        let bad_connector = json!({
            crate::harness_session::CONNECTOR_ARG: "Claude",
            "repo": "example/app",
            "prompt": "fix",
            "cwd": "/etc"
        });
        assert!(
            tool.start_edge_with(&cfg, &bad_connector, Some(edge_env()))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn start_edge_notifies_connector_on_start() {
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = hq_core::config::HqConfig::default();
        cfg.agent_host.handoff_cwd_allow = vec!["/srv/work".into()];
        let tool = spawn_tool(db.clone());
        let args = json!({
            crate::harness_session::CONNECTOR_ARG: "Claude on the web",
            "repo": "example/app",
            "prompt": "fix the bug",
            "cwd": "/srv/work/app"
        });
        let report = tool
            .start_edge_with(&cfg, &args, Some(edge_env()))
            .await
            .unwrap();
        let id = report["session_id"].as_str().unwrap();
        let notices =
            hq_db::value_items::list_by_state(&db, hq_core::types::ValueState::Pending).unwrap();
        assert!(
            notices
                .iter()
                .any(|n| n.source_task == "mcp-connector" && n.body.contains(id)),
            "expected connector start notice for {id}, got: {notices:?}"
        );
    }

    #[tokio::test]
    async fn start_edge_respects_job_card_host_repo_branch_and_cap() {
        let db = Arc::new(Database::open_memory().unwrap());
        let cfg = hq_core::config::HqConfig::default();
        let tool = spawn_tool(db.clone());
        let now = chrono::Utc::now().timestamp();

        // A job card pinned to another host ("laptop") refuses hq-edge ("local").
        let remote_card = hq_db::job_cards::create(
            &db,
            "web:t1",
            ("/srv/work/app", "laptop", "example/app", "hq/card-1"),
            (3600, 2),
            now,
        )
        .unwrap();
        let args = json!({ "repo": "example/app", "prompt": "fix" });
        let err = crate::harness_session::job_card::scoped(
            remote_card.id.clone(),
            tool.start_edge_with(&cfg, &args, Some(edge_env())),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("laptop"), "{err}");

        // A job card on "local" enforces repo, forces card branch, and respects max_helpers = 1.
        let local_card = hq_db::job_cards::create(
            &db,
            "web:t2",
            ("/srv/work/app", "local", "example/app", "hq/card-local"),
            (3600, 1),
            now,
        )
        .unwrap();
        // Wrong repo is refused.
        let wrong_repo = json!({ "repo": "other/app", "prompt": "fix" });
        let err = crate::harness_session::job_card::scoped(
            local_card.id.clone(),
            tool.start_edge_with(&cfg, &wrong_repo, Some(edge_env())),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("example/app"), "{err}");

        // First allowed start succeeds on the card's branch and consumes the 1 helper slot.
        let first = crate::harness_session::job_card::scoped(
            local_card.id.clone(),
            tool.start_edge_with(&cfg, &args, Some(edge_env())),
        )
        .await
        .unwrap();
        assert_eq!(first["branch"], "hq/card-local");
        let first_id = first["session_id"].as_str().unwrap();
        assert!(hq_db::job_cards::is_job_session(&db, first_id).unwrap());

        // Second start under the same card is refused by max_helpers = 1.
        let second_err = crate::harness_session::job_card::scoped(
            local_card.id.clone(),
            tool.start_edge_with(&cfg, &args, Some(edge_env())),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(second_err.contains("helpers"), "{second_err}");
    }

    /// A `Steps` stub that parks on `clone_repo` until dropped, so tests can inspect the live
    /// registry row before the machine finishes.
    struct HoldSteps(Arc<tokio::sync::Notify>);

    #[async_trait]
    impl crate::harness_session::edge::machine::Steps for HoldSteps {
        async fn clone_repo(
            &self,
            _workspace: &str,
            _repo: &str,
            _base: Option<&str>,
        ) -> Result<std::path::PathBuf> {
            self.0.notified().await;
            anyhow::bail!("cancelled")
        }
        fn models(&self) -> Vec<String> {
            Vec::new()
        }
        async fn code(
            &self,
            _: crate::harness_session::edge::machine::CoderRun,
        ) -> Result<crate::harness_session::edge::machine::CoderDone> {
            anyhow::bail!("unused")
        }
        async fn publish(
            &self,
            _: crate::harness_session::edge::machine::Publish<'_>,
        ) -> Result<String> {
            anyhow::bail!("unused")
        }
        async fn ci(&self, _: &str, _: &str) -> Result<crate::harness_session::edge::machine::Ci> {
            anyhow::bail!("unused")
        }
        async fn ci_tail(&self, _: &str, _: &str) -> Result<String> {
            anyhow::bail!("unused")
        }
    }

    #[tokio::test]
    async fn start_edge_always_drives_from_chat_and_ignores_drive_false() {
        let db = Arc::new(Database::open_memory().unwrap());
        let thread = db
            .with_conn(|c| Ok(hq_db::chat::create_thread(c, "Edge", "user", "user")?.thread_id))
            .unwrap();
        let cfg = hq_core::config::HqConfig::default();
        let tool = HarnessSessionSpawnTool {
            db: db.clone(),
            chat: Some(crate::harness_session::WatchingChat {
                thread: thread.clone(),
                driver_turn: false,
                from_ask: false,
            }),
        };

        let hold = Arc::new(tokio::sync::Notify::new());
        let env = || crate::harness_session::edge::Env {
            steps: Arc::new(HoldSteps(hold.clone())),
            allowed_repos: vec!["example/app".into()],
            limits: crate::harness_session::edge::machine::Limits::default(),
        };

        // Omitting `drive` with a goal and done criteria auto-enables Drive.
        let driven_args = json!({
            "repo": "example/app",
            "goal": "Fix the plant log truncation bug in src/log.rs",
            "done_criteria": "Unit test passes and CI is green on the pull request"
        });
        let driven = tool
            .start_edge_with(&cfg, &driven_args, Some(env()))
            .await
            .unwrap();
        let driven_id = driven["session_id"].as_str().unwrap().to_string();
        assert_eq!(driven["watched_by_thread"], thread);
        assert_eq!(driven["drive"], true);
        assert_eq!(driven["mode"], "drive");
        let row = db
            .with_conn(|c| registry::get(c, &driven_id))
            .unwrap()
            .unwrap();
        assert_eq!(row.owner_thread.as_deref(), Some(thread.as_str()));
        assert!(
            row.drive,
            "hq-edge spawned from chat should auto-enable Drive"
        );

        // `drive: false` is no longer an option: it is ignored and the helper is driven.
        let observe_args = json!({
            "repo": "example/app",
            "goal": "Fix the plant log truncation bug in src/log.rs",
            "done_criteria": "Unit test passes and CI is green on the pull request",
            "drive": false
        });
        let observed = tool
            .start_edge_with(&cfg, &observe_args, Some(env()))
            .await
            .unwrap();
        let observed_id = observed["session_id"].as_str().unwrap().to_string();
        assert_eq!(observed["drive"], true);
        let obs_row = db
            .with_conn(|c| registry::get(c, &observed_id))
            .unwrap()
            .unwrap();
        assert!(obs_row.drive, "no argument can keep hq-edge out of Drive");

        // Clean up background tasks.
        let _ = crate::harness_session::edge::stop(&db, &driven_id);
        let _ = crate::harness_session::edge::stop(&db, &observed_id);
    }
}
