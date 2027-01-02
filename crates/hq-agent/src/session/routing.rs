//! Message routing, tool dispatch, and parallel execution.

use anyhow::Result;
use hq_core::types::{SessionEvent, ToolCall, ToolResultContent};
use tracing::{debug, warn};

use super::AgentSession;
use super::routes::{PendingRoute, Routes};
use hq_db::tool_routing::Outcome;

/// A tool call running this long is logged, once, so a stuck step can be traced afterwards.
const SLOW_TOOL_LOG_AFTER: std::time::Duration = std::time::Duration::from_secs(60);

/// Largest schema sent ahead with a hint. It rides in every call of the turn, used or not.
const READY_SCHEMA_BYTES: usize = 4_000;

/// How a finished call ended, for its route record. `performed` is false when the tool did not get
/// done: a rule or an owner card held it, it could not run, or it ran out of time.
fn outcome_of(result: &Result<hq_core::types::ToolResult>, performed: bool) -> Outcome {
    match result {
        Err(e) if hq_db::tool_usage::classify_failure(e) == "refused" => Outcome::Refused,
        Err(_) => Outcome::Failed,
        Ok(_) if !performed => Outcome::NotDone,
        Ok(_) => Outcome::Ok,
    }
}

/// What the model needs to run `name` through `call_tool` without searching for it first.
/// `None` for a tool whose schema is too big to send on a guess.
fn ready_to_run(tools: &crate::tools::ToolRegistry, name: &str) -> Option<String> {
    let def = tools.definition_for(name)?;
    let schema = def.parameters.to_string();
    if schema.len() > READY_SCHEMA_BYTES {
        return None;
    }
    let shape = hq_tool_api::registry::signature_of(&def.name, &def.parameters);
    let mut text = format!(
        "No search needed for `{name}`: if it is what you want, run it now with call_tool.\n\
         - {shape}\n  schema: {schema}"
    );
    if let Some(note) = tools.behavioral_note_for(name, crate::tools::MAX_BEHAVIORAL_NOTE_CHARS) {
        text.push_str(&format!("\n  usage: {note}"));
    }
    Some(text)
}

impl AgentSession {
    /// Run one tool through the full dispatch path, for tests outside this module.
    #[cfg(test)]
    pub(crate) async fn call_tool_for_test(
        &self,
        name: &str,
        arguments: serde_json::Value,
    ) -> Result<hq_core::types::ToolResult> {
        let call = ToolCall {
            id: "test-call".to_string(),
            name: name.to_string(),
            arguments,
        };
        self.execute_tool(&call).await
    }

    /// Execute a single tool call with harness policy enforcement.
    /// Run one tool call and note how long it took, from its own start (a call that waited behind
    /// a mutating one in its batch is not charged for the wait).
    pub(crate) async fn execute_tool(&self, tc: &ToolCall) -> Result<hq_core::types::ToolResult> {
        let started_at = super::timing::unix_ms();
        let clock = std::time::Instant::now();
        let result = {
            let run = async {
                match tc.name.as_str() {
                    hq_tools::run_steps::TOOL => self.run_steps(tc).await,
                    _ => self.execute_tool_untimed(tc).await,
                }
            };
            tokio::pin!(run);
            // A call that is still running after a minute is logged once, by name, so a turn that
            // sits on one step can be traced afterwards. It is not cut short: Stop and Send now
            // are the owner's way out, and a long command or helper wait is not a fault.
            tokio::select! {
                result = &mut run => result,
                () = tokio::time::sleep(SLOW_TOOL_LOG_AFTER) => {
                    warn!(tool = %tc.name, call = %tc.id, after_s = SLOW_TOOL_LOG_AFTER.as_secs(), "tool call still running");
                    run.await
                }
            }
        };
        let took = clock.elapsed().as_millis() as u64;
        if took >= SLOW_TOOL_LOG_AFTER.as_millis() as u64 {
            warn!(tool = %tc.name, call = %tc.id, took_ms = took, "tool call was slow");
        }
        self.tool_timings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(tc.id.clone(), (started_at, took));
        result
    }

    pub(super) async fn execute_tool_untimed(
        &self,
        tc: &ToolCall,
    ) -> Result<hq_core::types::ToolResult> {
        // Backstop, redundant by design: `ToolGuardian::build_registry` is the
        // authoritative gate and already excludes autonomy-restricted tools
        // from an unattended session's registry entirely, so this branch
        // should be unreachable. Kept in case a future change to
        // `GovernedRegistry`'s privacy or a new construction path bypasses it.
        if !self.config.is_live_user_turn {
            let requires_live = {
                let tools = self.tools.lock().await;
                tools
                    .get(&tc.name)
                    .map(|t| t.requires_live_user_turn())
                    .unwrap_or(false)
            };
            if requires_live {
                warn!(
                    tool = %tc.name,
                    agent_name = %self.config.agent_name,
                    "blocked autonomy-restricted tool in a non-live session (backstop)"
                );
                return Ok(hq_core::types::ToolResult {
                    content: vec![ToolResultContent {
                        r#type: "text".to_string(),
                        text: format!(
                            "[BLOCKED] '{}' requires a live user turn and cannot run in an autonomous session. Tell the owner what \
                             you need so they can ask for it in chat.",
                            tc.name
                        ),
                    }],
                    details: None,
                    context_modifier: None,
                });
            }
        }

        if tc.name == super::drop_output::DROP_TOOL {
            // Applied in `process_tool_results`, which can change the history; this only answers.
            return Ok(hq_core::types::ToolResult {
                content: vec![ToolResultContent {
                    r#type: "text".to_string(),
                    text: String::new(),
                }],
                details: None,
                context_modifier: None,
            });
        }

        if tc.name == "tool_search" {
            return self.handle_tool_search(&tc.arguments).await;
        }

        if tc.name == super::read_script::SCRIPT_TOOL {
            return Ok(self.run_read_script(tc).await);
        }

        self.run_registered_tool(tc).await
    }

    /// Run a tool from the registry under this session's rules, and log the call.
    pub(super) async fn run_registered_tool(
        &self,
        tc: &ToolCall,
    ) -> Result<hq_core::types::ToolResult> {
        let call_started = std::time::Instant::now();
        let (tool, deferred) = {
            // Take a cloneable execution handle, then drop the registry lock
            // *before* awaiting `execute`. Holding the global mutex across the
            // await would serialize otherwise-parallel read-only tools. Governance
            // (call counters, denial tracking) is unaffected: the handle points at
            // the same governed instance and its state is internally shared.
            let tools = self.tools.lock().await;
            match tools.get_shared(&tc.name) {
                Some(tool) => (tool, tools.is_deferred(&tc.name)),
                None => {
                    let suggestion = tools.did_you_mean(&tc.name);
                    self.note_routing(
                        if suggestion.is_empty() {
                            hq_db::tool_routing::UNKNOWN_TOOL
                        } else {
                            hq_db::tool_routing::UNKNOWN_TOOL_HELPED
                        },
                        &tc.name,
                    );
                    // A chat that used the shell on another device, or before this one stopped
                    // offering it, still reads of it in its history.
                    if tc.name == crate::governance::folder_scope::BASH_TOOL {
                        anyhow::bail!("{}", crate::bash_sandbox::REFUSAL_NO_SANDBOX);
                    }
                    return Err(anyhow::anyhow!("unknown tool: {}.{suggestion}", tc.name));
                }
            }
        };

        // Held from here, so a call that Stop drops is still recorded, as cancelled.
        let route = self.telemetry_db.clone().map(|db| {
            let route = self.routes().of(&tc.name, deferred);
            PendingRoute::new(db, &self.session_id, &tc.name, route)
        });
        let (result, performed) =
            super::second_route::observing(crate::middleware_runtime::tap_tool_elapsed(
                &tc.name,
                hq_tools::advisor::observed(
                    &tc.id,
                    |event| self.emit(event),
                    tool.execute(&tc.id, self.attested_arguments(&tc.arguments)),
                ),
            ))
            .await;
        if let Ok(res) = &result {
            self.note_lease(&tc.name, res);
            self.stash_tool_pictures(&tc.id, res);
        }
        // What the call did, for the capability counts: a fixed tag, never an argument.
        let operation = result.as_ref().ok().and_then(|res| {
            let text = res.content.first().map(|c| c.text.as_str());
            self.turn_work
                .operation(&tc.name, &tc.arguments, text.unwrap_or_default(), performed)
        });
        // Record tool usage telemetry (non-fatal, fire-and-forget).
        if let Some(db) = self.telemetry_db.clone() {
            let agent_name = self.config.agent_name.clone();
            let session_id = self.session_id.clone();
            let tool_name = tc.name.clone();
            let origin = self.config.tool_origin;
            let success = result.is_ok();
            let error_msg = result.as_ref().err().map(|e| e.to_string());
            let error_class = result
                .as_ref()
                .err()
                .map(hq_db::tool_usage::classify_failure);
            let result_bytes = result.as_ref().map(|r| r.text().len() as i64).unwrap_or(0);
            let duration_ms = call_started.elapsed().as_millis() as i64;
            let at = hq_db::tool_usage::now_epoch();
            let route = route.map(|pending| pending.settle(outcome_of(&result, performed)));
            tokio::task::spawn_blocking(move || {
                // The route first: once the call is counted, how it was come to is there too.
                if let Some(write) = route {
                    write();
                }
                let _ = db.with_conn(|conn| {
                    hq_db::tool_usage::record_call(
                        conn,
                        &hq_db::tool_usage::ToolCallRecord {
                            tool_name: &tool_name,
                            agent_name: &agent_name,
                            session_id: &session_id,
                            origin,
                            success,
                            error_class,
                            duration_ms,
                            result_bytes,
                            error_msg: error_msg.as_deref(),
                            operation: operation.as_deref(),
                            at,
                        },
                    )
                });
            });
        }

        result
    }

    /// The "tools that may fit" line for this message, worked out on the device from the message
    /// and the tools not loaded yet (see `crate::tool_hint`). `None` for most turns. The tools it
    /// names are remembered so a later load of one can be counted as the hint being followed.
    pub(super) async fn tool_hint_line(&mut self, message: &str) -> Option<String> {
        let (deferred, loaded, can_run_own) = {
            let tools = self.tools.lock().await;
            (
                tools.deferred_catalog(),
                tools.loaded_catalog(),
                tools.names().any(|n| n == hq_tools::my_tool::TOOL),
            )
        };
        // A backend with no tools of ours can neither search for a name nor run one.
        let names = match self.backend.root_capabilities().tools {
            true => crate::tool_hint::likely_tools(message, &deferred, &loaded),
            false => Vec::new(),
        };
        self.last_hinted = names.clone();
        let own = can_run_own
            .then_some(self.telemetry_db.as_ref())
            .flatten()
            .and_then(|db| hq_tools::my_tool::hint_line(db, message));
        if !names.is_empty() {
            self.note_routing(hq_db::tool_routing::HINT_SHOWN, &names.join(","));
        }
        // With the tool list held still, a search only hands over a schema. Sending the best
        // match's with its name saves that whole model call.
        let ready = match names.first() {
            Some(name) if self.stable_tools => {
                ready_to_run(&*self.tools.lock().await, name).map(|text| (name.clone(), text))
            }
            _ => None,
        };
        let (ready_name, ready) = ready.unzip();
        if let (Some(name), Some(text)) = (&ready_name, &ready) {
            self.note_schema_sent(name, text.len());
        }
        self.routes().new_message(ready_name.clone());
        self.set_ready_hint(ready_name);
        let found = crate::tool_hint::hint_lines(&names, ready.as_deref());
        match (found, own) {
            (Some(a), Some(b)) => Some(format!("{a}\n{b}")),
            (a, b) => a.or(b),
        }
    }

    pub(super) fn routes(&self) -> std::sync::MutexGuard<'_, Routes> {
        self.routes.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Count what a schema sent ahead of a search added to the request.
    fn note_schema_sent(&self, tool: &str, bytes: usize) {
        let Some(db) = self.telemetry_db.clone() else {
            return;
        };
        let session_id = self.session_id.clone();
        let tool = tool.to_string();
        tokio::task::spawn_blocking(move || {
            let _ = db.with_conn(|conn| {
                hq_db::tool_routing::record_schema_sent(conn, &session_id, &tool, bytes)
            });
        });
    }

    pub(super) fn set_ready_hint(&self, name: Option<String>) {
        *self.ready_hint.lock().unwrap_or_else(|e| e.into_inner()) = name;
    }

    /// Count the hint as followed, once, when `name` is the tool whose schema it sent ahead.
    pub(super) fn note_ready_hint_used(&self, name: &str) {
        let used = self
            .ready_hint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take_if(|ready| ready == name);
        if used.is_some() {
            self.note_routing(hq_db::tool_routing::HINT_FOLLOWED, name);
        }
    }

    /// The plan note for this message (see `crate::plan_note`). `None` for a quick ask, for a
    /// session that does not plan, and for a turn the owner did not type.
    ///
    /// A note that names `split_work` hands the tool over with it: a model told to go and load
    /// one first mostly carries on without it.
    pub(super) async fn plan_note_for(&self, message: &str) -> Option<String> {
        if !self.plan_notes || self.taint.as_ref().is_some_and(|t| !t.owner_started()) {
            return None;
        }
        let mut tools = self.tools.lock().await;
        let mut note =
            crate::plan_note::plan_note(message, |wanted| tools.names().any(|n| n == wanted))?;
        let split = hq_tools::split_work::TOOL;
        if tools.names().any(|n| n == split) {
            self.routes().handed(split);
            if !self.stable_tools {
                tools.activate(split);
            } else if let Some(def) = tools.definition_for(split) {
                // The tool list stays as it is here, so the schema goes in the note.
                note.push_str(&format!(
                    "\n`{split}` runs through `call_tool`. Its arguments: {}",
                    def.parameters
                ));
            }
        }
        Some(note)
    }

    /// Count one tool-finding event (a search hit or miss, a tool loaded, a wrong tool name) in
    /// the local `tool_routing_events` table. Fire and forget, like the usage log: it never
    /// fails or slows a call, and it stores a kind and a tool name, never what was searched for.
    pub(super) fn note_routing(&self, kind: &'static str, tool: &str) {
        let Some(db) = self.telemetry_db.clone() else {
            return;
        };
        let session_id = self.session_id.clone();
        let tool = tool.to_string();
        tokio::task::spawn_blocking(move || {
            let _ =
                db.with_conn(|conn| hq_db::tool_routing::record(conn, &session_id, kind, &tool));
        });
    }

    /// The arguments a tool is called with: the model's, minus anything that claims to be the
    /// runtime's, plus what this session attests about itself.
    ///
    /// Tools learn who is calling only from `_hq_*` arguments (a connector's label, a verified
    /// session, the markers below). The model chooses its arguments, so any `_hq_*` key it sent
    /// is dropped before this session's own are added; otherwise it could name itself as another
    /// session or a connector. The MCP gateway does the same for its callers.
    pub(super) fn attested_arguments(&self, arguments: &serde_json::Value) -> serde_json::Value {
        use hq_tools::provenance::{
            NATIVE_AGENT_ARG, NATIVE_BACKEND_ARG, NATIVE_LEASES_ARG, NATIVE_MODEL_ARG,
            NATIVE_RUN_ARG, NATIVE_SESSION_ARG, NATIVE_TAINTED_ARG, NATIVE_UNPROMPTED_ARG,
        };

        let mut args = arguments.clone();
        let Some(object) = args.as_object_mut() else {
            return args;
        };
        object.retain(|key, _| !key.starts_with("_hq_"));
        object.insert(NATIVE_SESSION_ARG.into(), self.session_id.clone().into());
        object.insert(
            NATIVE_AGENT_ARG.into(),
            self.config.agent_name.clone().into(),
        );
        // Which model is running this turn, and which turn it is: `hq_advise` picks another model
        // family and counts its calls per turn from these.
        object.insert(NATIVE_RUN_ARG.into(), self.run_id.clone().into());
        object.insert(NATIVE_BACKEND_ARG.into(), self.turn_backend.clone().into());
        object.insert(
            NATIVE_MODEL_ARG.into(),
            self.last_resolved_model.clone().unwrap_or_default().into(),
        );
        // A session that cannot say counts as tainted, as the skill review does.
        let tainted = self.taint.as_ref().is_none_or(|t| t.is_hard_tainted());
        object.insert(NATIVE_TAINTED_ARG.into(), tainted.into());
        if self.taint.as_ref().is_none_or(|t| !t.owner_started()) {
            object.insert(NATIVE_UNPROMPTED_ARG.into(), true.into());
        }
        let leases = self
            .held_leases
            .lock()
            .map(|held| held.clone())
            .unwrap_or_default();
        if !leases.is_empty() {
            object.insert(NATIVE_LEASES_ARG.into(), leases.into());
        }
        args
    }

    /// Remember the id of a task lease this session was just handed by `task_claim` or
    /// `task_next`. The id is not secret (the token is, and is not kept).
    pub(super) fn note_lease(&self, tool: &str, result: &hq_core::types::ToolResult) {
        const MAX_HELD: usize = 8;
        if !matches!(tool, "task_claim" | "task_next") {
            return;
        }
        let text: String = result.content.iter().map(|c| c.text.as_str()).collect();
        let Some(id) = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| {
                v.get("lease_id")
                    .and_then(|id| id.as_str().map(str::to_string))
            })
        else {
            return;
        };
        if let Ok(mut held) = self.held_leases.lock()
            && !held.contains(&id)
        {
            held.push(id);
            if held.len() > MAX_HELD {
                held.remove(0);
            }
        }
    }

    /// Handle the built-in `tool_search` meta-tool.
    ///
    /// Searches the deferred tool catalog by keyword and returns full definitions
    /// for matching tools, enabling the agent to discover tools not in the initial
    /// prompt (saving ~4500 tokens/turn).
    /// The picture note for this message (see `crate::show_note`), handing the canvas over with
    /// it so no search stands between the model and drawing. Also remembers what was asked, for the
    /// check before the run ends.
    pub(super) async fn show_note_for(&mut self, message: &str) -> Option<String> {
        use crate::show_note::{CANVAS, note, show_ask};
        self.show_ask = None;
        if !self.show_notes || self.taint.as_ref().is_some_and(|t| !t.owner_started()) {
            return None;
        }
        let ask = show_ask(message)?;
        let mut tools = self.tools.lock().await;
        if !tools.names().any(|n| n == CANVAS) {
            return None;
        }
        let mut text = note(ask).to_string();
        if let Some(usage) =
            tools.behavioral_note_for(CANVAS, crate::tools::MAX_BEHAVIORAL_NOTE_CHARS)
        {
            text.push_str(&format!("\n{usage}"));
        }
        self.routes().handed(CANVAS);
        if !self.stable_tools {
            tools.activate(CANVAS);
        } else if let Some(def) = tools.definition_for(CANVAS) {
            text.push_str(&format!(
                "\n`{CANVAS}` runs through `call_tool`. Its arguments: {}",
                def.parameters
            ));
        }
        self.show_ask = Some(ask);
        Some(text)
    }

    pub(super) async fn handle_tool_search(
        &self,
        args: &serde_json::Value,
    ) -> Result<hq_core::types::ToolResult> {
        let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
        let max_results = args
            .get("max_results")
            .and_then(|v| v.as_u64())
            .unwrap_or(5) as usize;

        let mut tools = self.tools.lock().await;
        let catalog = tools.deferred_catalog();

        let matches = rank_tool_matches(&catalog, query, max_results);
        // Searching for something that is already in hand would otherwise load a near miss.
        let in_hand = loaded_answer(&tools.loaded_catalog(), &catalog, query).and_then(|name| {
            let def = tools.definition_for(&name)?;
            let shape = hq_tool_api::registry::signature_of(&def.name, &def.parameters);
            Some(format!(
                "Already loaded, call it directly without searching: {shape}\n\n"
            ))
        });

        self.note_routing(
            if matches.is_empty() {
                hq_db::tool_routing::SEARCH_MISS
            } else {
                hq_db::tool_routing::SEARCH_HIT
            },
            "",
        );
        if matches.is_empty() {
            let names: Vec<&str> = catalog.iter().map(|(n, _)| n.as_str()).collect();
            let near: Vec<&str> = hq_tool_api::tool_rank::nearest(&names, query, 5)
                .into_iter()
                .map(|i| names[i])
                .collect();
            let text = if near.is_empty() {
                format!(
                    "No deferred tools match query \"{query}\". {} deferred tools exist; try other words for what you want to do.",
                    catalog.len()
                )
            } else {
                format!(
                    "No deferred tools match query \"{query}\". Closest names: {}.",
                    near.join(", ")
                )
            };
            return Ok(hq_core::types::ToolResult {
                content: vec![ToolResultContent {
                    r#type: "text".to_string(),
                    text: in_hand.unwrap_or(text),
                }],
                details: None,
                context_modifier: None,
            });
        }

        let found: Vec<String> = matches.iter().map(|(name, _)| name.clone()).collect();
        for name in &found {
            // Declared from the next request on, so the model can call it like any other tool.
            if !self.stable_tools {
                tools.activate(name);
            }
            self.note_routing(hq_db::tool_routing::ACTIVATION, name);
            self.routes().found(name);
            if self.last_hinted.contains(name) {
                self.note_routing(hq_db::tool_routing::HINT_FOLLOWED, name);
                self.set_ready_hint(None);
            }
        }
        // The full schema reaches the model as a declared tool on the next request, so the
        // result only needs the call shape and what the tool is for.
        let mut output = String::from(if self.stable_tools {
            "Found. Run one with call_tool: its name, and args that fit the schema given here.\n\n"
        } else {
            "Loaded. You can call these now; the full parameter schema is attached to each.\n\n"
        });
        if let Some(in_hand) = in_hand {
            output.insert_str(0, &in_hand);
        }
        for name in &found {
            if let Some(def) = tools.definition_for(name) {
                let shape = hq_tool_api::registry::signature_of(&def.name, &def.parameters);
                let hint = catalog
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, h)| h.as_str())
                    .unwrap_or("");
                output.push_str(&format!("- {shape}: {hint}\n"));
                if self.stable_tools {
                    output.push_str(&format!("  schema: {}\n", def.parameters));
                }
            }
        }
        // The usage notes of tools that were not loaded stay out of the system message (it is
        // the cached front of every request); the ones just loaded arrive here instead.
        let notes: Vec<String> = found
            .iter()
            .filter_map(|name| {
                tools
                    .behavioral_note_for(name, crate::tools::MAX_BEHAVIORAL_NOTE_CHARS)
                    .map(|note| format!("- **{name}**: {note}\n"))
            })
            .collect();
        if !notes.is_empty() {
            output.push_str("\nUsage notes:\n");
            notes.iter().for_each(|n| output.push_str(n));
        }

        Ok(hq_core::types::ToolResult {
            content: vec![ToolResultContent {
                r#type: "text".to_string(),
                text: output,
            }],
            details: None,
            context_modifier: None,
        })
    }

    /// Execute tool calls, parallelizing **contiguous** runs of read-only
    /// (concurrent-safe) tools while preserving overall call order.
    ///
    /// The model's tool-call order is a contract: a `read` issued after a `write`
    /// must observe the write, and two writes must not be reordered. So the batch
    /// is split at every mutating call — each maximal run of adjacent read-only
    /// calls runs together via `join_all`, and each mutating call runs alone, in
    /// place. This keeps read-read concurrency (the common, safe case) without
    /// ever floating a read across a neighbouring write. Results are returned in
    /// the original call order.
    pub(super) async fn execute_tools_parallel(
        &self,
        tool_calls: &[ToolCall],
    ) -> Vec<(String, Option<String>)> {
        if tool_calls.len() <= 1 {
            let mut results = Vec::with_capacity(tool_calls.len());
            for tc in tool_calls {
                self.emit(SessionEvent::ToolStart {
                    tool_name: tc.name.clone(),
                    tool_call_id: tc.id.clone(),
                    arguments: tc.arguments.clone(),
                });
                if let Some(preview) = tool_arg_preview(&tc.name, &tc.arguments) {
                    self.emit(SessionEvent::ToolProgress {
                        tool_name: tc.name.clone(),
                        tool_call_id: tc.id.clone(),
                        message: preview,
                    });
                }
                let result = self.execute_tool(tc).await;
                results.push(Self::format_tool_result(&result));
            }
            return results;
        }

        let mut is_readonly = Vec::with_capacity(tool_calls.len());
        {
            let tools = self.tools.lock().await;
            for tc in tool_calls {
                let readonly = tools
                    .get(&tc.name)
                    .map(|t| t.is_read_only())
                    .unwrap_or(false);
                is_readonly.push(readonly);
            }
        }

        for tc in tool_calls {
            self.emit(SessionEvent::ToolStart {
                tool_name: tc.name.clone(),
                tool_call_id: tc.id.clone(),
                arguments: tc.arguments.clone(),
            });
            if let Some(preview) = tool_arg_preview(&tc.name, &tc.arguments) {
                self.emit(SessionEvent::ToolProgress {
                    tool_name: tc.name.clone(),
                    tool_call_id: tc.id.clone(),
                    message: preview,
                });
            }
        }

        debug!(
            count = tool_calls.len(),
            readonly = is_readonly.iter().filter(|&&r| r).count(),
            mutating = is_readonly.iter().filter(|&&r| !r).count(),
            "executing tool batch: contiguous read-only runs in parallel, order preserved"
        );

        // Calls that would each put a card on the owner's phone can share one (`run_steps.rs`).
        let batch = {
            let tools = self.tools.lock().await;
            Self::batch_of(tool_calls, &is_readonly, |name| tools.get_shared(name))
        };
        let mut results: Vec<Option<(String, Option<String>)>> = vec![None; tool_calls.len()];
        let mut i = 0;
        while i < tool_calls.len() {
            if is_readonly[i] {
                // Consume the maximal contiguous run of read-only calls at `i` and
                // run them together — safe because no mutating call sits between
                // them to reorder around.
                let start = i;
                while i < tool_calls.len() && is_readonly[i] {
                    i += 1;
                }
                if i - start == 1 {
                    let result = self.execute_tool(&tool_calls[start]).await;
                    results[start] = Some(Self::format_tool_result(&result));
                } else {
                    let futures: Vec<_> = tool_calls[start..i]
                        .iter()
                        .map(|tc| self.execute_tool(tc))
                        .collect();
                    let group = futures::future::join_all(futures).await;
                    for (offset, result) in group.iter().enumerate() {
                        results[start + offset] = Some(Self::format_tool_result(result));
                    }
                }
            } else {
                // A mutating call is a barrier: run it alone, in place, so reads on
                // either side never float across it.
                let result = self
                    .execute_in_reply(&tool_calls[i], i, batch.as_ref())
                    .await;
                results[i] = Some(Self::format_tool_result(&result));
                i += 1;
            }
        }

        results.into_iter().map(|r| r.unwrap()).collect()
    }

    /// Format a tool result into a (text, context_modifier) pair.
    pub(super) fn format_tool_result(
        result: &Result<hq_core::types::ToolResult>,
    ) -> (String, Option<String>) {
        match result {
            Ok(tr) => (tr.text(), tr.context_modifier.clone()),
            Err(e) => (format!("Error: {}", hq_tool_api::util::error_text(e)), None),
        }
    }
}

/// Build a short, human-readable preview of a tool call's salient argument, used
/// for live progress visibility (Telegram activity feed, web UI). Returns None when
/// there's nothing useful to show. Kept generic so new tools surface automatically.
pub(crate) fn tool_arg_preview(name: &str, args: &serde_json::Value) -> Option<String> {
    let get = |k: &str| args.get(k).and_then(|v| v.as_str());
    let n = name.to_lowercase();

    let raw = if n == "bash" || n.ends_with("shell") {
        get("command").map(|c| format!("$ {c}"))
    } else if n.contains("search") || n == "grep" {
        get("query")
            .or_else(|| get("pattern"))
            .or_else(|| get("q"))
            .map(|q| format!("\u{201C}{}\u{201D}", hq_core::redact::redact_secrets(q)))
    } else if n.contains("subagent") || n.contains("spawn") || n == "coordinator" {
        get("agent_type")
            .or_else(|| get("agent"))
            .or_else(|| get("role"))
            .map(|a| {
                format!(
                    "\u{2192} {a}: {}",
                    get("task").or_else(|| get("instruction")).unwrap_or("")
                )
            })
    } else if n.contains("web_fetch") || n.contains("fetch") {
        get("url").map(|u| u.to_string())
    } else if n.contains("write") || n.contains("note") {
        get("path")
            .or_else(|| get("file_path"))
            .or_else(|| get("title"))
            .or_else(|| get("folder"))
            .map(|p| p.to_string())
    } else {
        // read / edit / generic: prefer a path-like arg, else first string.
        get("path")
            .or_else(|| get("file_path"))
            .or_else(|| get("file"))
            .or_else(|| get("files"))
            .map(|p| p.to_string())
            .or_else(|| {
                args.as_object()
                    .and_then(|o| o.values().find_map(|v| v.as_str()).map(|s| s.to_string()))
            })
    }?;

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let preview: String = trimmed.chars().take(90).collect();
    Some(if trimmed.chars().count() > 90 {
        format!("{preview}\u{2026}")
    } else {
        preview
    })
}

#[cfg(test)]
mod arg_preview_tests {
    use super::tool_arg_preview;
    use serde_json::json;

    #[test]
    fn bash_shows_command() {
        let p = tool_arg_preview("bash", &json!({"command": "cargo test -p hq-web"})).unwrap();
        assert!(p.starts_with("$ cargo test"), "{p}");
    }

    #[test]
    fn search_shows_query() {
        let p = tool_arg_preview("vault_search", &json!({"query": "Value Bus"})).unwrap();
        assert!(p.contains("Value Bus"), "{p}");
    }

    #[test]
    fn read_shows_path() {
        let p = tool_arg_preview("read_file", &json!({"path": "crates/hq-web/src/ws.rs"})).unwrap();
        assert_eq!(p, "crates/hq-web/src/ws.rs");
    }

    #[test]
    fn subagent_shows_target() {
        let p = tool_arg_preview(
            "spawn_subagent",
            &json!({"agent_type": "researcher", "task": "find X"}),
        )
        .unwrap();
        assert!(p.contains("researcher"), "{p}");
    }

    #[test]
    fn empty_args_is_none() {
        assert!(tool_arg_preview("noop", &json!({})).is_none());
    }

    #[test]
    fn a_credential_in_a_search_query_is_not_shown_in_the_live_preview() {
        let p = tool_arg_preview(
            "web_search",
            &json!({"query": "why does sk-or-v1-0123456789abcdef0123456789abcdef fail"}), // gitleaks:allow
        )
        .unwrap();
        assert!(!p.contains("0123456789abcdef"), "{p}");
        assert!(p.contains("[REDACTED]"), "{p}");
    }
}

/// Catalogue entries that match the query, best first and catalogue order among equals, at most
/// `max_results`. Scoring is the shared offline ranker in `hq_tool_api::tool_rank`, so native
/// `tool_search` and the gateway's `hq_discover` find the same tools for the same words.
/// The loaded tool that answers `query` better than anything deferred, if one does.
fn loaded_answer(
    loaded: &[(String, String)],
    deferred: &[(String, String)],
    query: &str,
) -> Option<String> {
    let both: Vec<(String, String)> = loaded.iter().chain(deferred).cloned().collect();
    let best = &rank_tool_matches(&both, query, 1).first()?.0;
    loaded
        .iter()
        .any(|(name, _)| name == best)
        .then(|| best.clone())
}

fn rank_tool_matches<'a>(
    catalog: &'a [(String, String)],
    query: &str,
    max_results: usize,
) -> Vec<&'a (String, String)> {
    let docs: Vec<hq_tool_api::tool_rank::RankDoc<'_>> = catalog
        .iter()
        .map(|(name, hint)| hq_tool_api::tool_rank::RankDoc {
            name,
            hint,
            description: "",
            keywords: &[],
        })
        .collect();
    hq_tool_api::tool_rank::rank(&docs, query, max_results)
        .into_iter()
        .map(|i| &catalog[i])
        .collect()
}

#[cfg(test)]
mod tool_search_tests {
    use super::{loaded_answer, rank_tool_matches};

    fn cat() -> Vec<(String, String)> {
        [
            ("vault_inventory", "List notes in the vault"),
            ("office_create", "Make a spreadsheet, document or dashboard"),
            ("office_export", "Export an office file"),
            ("web_fetch", "Fetch a page"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
    }

    #[test]
    fn a_search_for_something_in_hand_names_the_loaded_tool() {
        let loaded = vec![(
            "notify_owner".to_string(),
            "Send the owner a notification".to_string(),
        )];
        assert_eq!(
            loaded_answer(&loaded, &cat(), "send a notification").as_deref(),
            Some("notify_owner")
        );
        assert_eq!(
            loaded_answer(&loaded, &cat(), "export an office file"),
            None
        );
        assert_eq!(loaded_answer(&loaded, &cat(), "zzzz"), None);
    }

    fn names(q: &str, n: usize) -> Vec<String> {
        rank_tool_matches(&cat(), q, n)
            .into_iter()
            .map(|e| e.0.clone())
            .collect()
    }

    #[test]
    fn long_sentence_finds_office_create() {
        let got = names(
            "I need to make a spreadsheet and a dashboard for the team",
            5,
        );
        assert_eq!(got.first().map(String::as_str), Some("office_create"));
    }

    #[test]
    fn single_word_still_matches_and_ranks_by_terms() {
        assert_eq!(names("office", 5), vec!["office_export", "office_create"]);
        assert_eq!(names("export office file", 5)[0], "office_export");
    }

    #[test]
    fn max_results_caps_and_nonsense_matches_nothing() {
        assert_eq!(names("office", 1).len(), 1);
        assert!(names("zzzz qqqq", 5).is_empty());
        assert!(names("", 5).is_empty());
    }
}
