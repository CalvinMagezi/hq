# Agent sessions, sub-agents and governance

Notes for working under `crates/hq-agent/`, moved out of the root `CLAUDE.md` so an assistant loads them only when it is in this area. The root file has the rules that apply everywhere.

## Entry points

| What | Path |
|------|------|
| Agent session | `crates/hq-agent/src/session/mod.rs` |
| Another route before a run gives up (owner's web chat: a reply that opens on "I couldn't" is asked once more, never past a refusal or a waiting card; `Holds` is what the gate held back) and waiting out a model call that fails mid-run | `crates/hq-agent/src/session/second_route.rs`, wired in `session/loop.rs` and `governance/governed_tool.rs` |
| Context meter (append-only `[meter]` line after tool steps when the loop will call the model again; `agent.context_meter`, default on) | `crates/hq-agent/src/session/meter.rs`, `CONTEXT_METER_PREFIX` and `is_context_meter_message` in `crates/hq-core/src/types/mod.rs` |
| `read_script` (a read-only Rhai script that chains reads in one model call; `agent.read_script`, default on, changeable from chat). Every `tool(..)` call in it goes through `run_registered_tool`, so the governed rules apply; callable tools are `hq_tools::read_runs::is_read_tool` that also say `is_read_only`. Measured by `hq_db::read_runs` (`hq usage turns`) | `crates/hq-agent/src/session/read_script.rs` |
| Sub-agent dispatch | `crates/hq-agent/src/agents/service.rs`, `crates/hq-agent/src/agents/tool.rs` |
| Context fold (long chats as append-only summary blocks over `chat_messages` plus a raw tail, `context_fold:` config), chat history search and restore, the in-turn compactor and tool-output spill | `crates/hq-agent/src/fold/` (`mod.rs` view, cut, fold and distill, relations; `rules.rs` the summary rules; `topic_index.rs` the topics list added last to the main chat's history, `topic_summary.rs` the model call that writes a topic summary, `topic_classify.rs` the opt-in sorter of loose chat), `crates/hq-db/src/thread_folds.rs` and `chat_search.rs` (`sql/115_thread_folds.sql`, `sql/116_chat_search.sql`), `thread_history` in `crates/hq-web/src/ws/mod.rs`, `fold_blocks` in `crates/hq-relay/src/native_run.rs`, `crates/hq-tools/src/session_search.rs` (`session_search`, `history_restore`), `crates/hq-tools/src/topic_manage.rs` (`topic_manage`, refused after outside text by `tainted_calls::topic_refusal`), `crates/hq-tools/src/topic_read.rs` (`topic_read`, the topic filter and `#tag` the two share; a deferred tool, registered only while Topics is on), `crates/hq-tools/src/spill.rs` (`tool_output_read`), `crates/hq-agent/src/session/context.rs`, `session/compaction_memo.rs` (a chat turn's summaries kept in memory for its next message, keyed by chat, model and a fingerprint of the saved messages covered; surfaces name the chat in `NativeHqHooks::history_chat`), `crates/hq-agent/tests/fold_recall.rs` (also the topic-index byte-prefix tests), `topic_recall.rs` (three interleaved subjects, recall and leakage; its invented scenario, scorer and classifier-label scoring are in `tests/common/topics.rs`) and `fold_graph.rs`, `docs/plans/context-fold.md` |
| Context engine | `crates/hq-agent/src/context/engine.rs` |
| Memory recall per message (`daemon.memory_recall`): the `TurnRecall` hook is called in `run_prompt` and its text joins the one `TURN_CONTEXT_HEADER` note (so the cached system prompt never changes); `shadow` logs only, `query` shows it, `recent` and `off` look nothing up. Only the owner's sessions get one. Time-limited to 150 ms, any failure is silence | `crates/hq-agent/src/native_hq/recall.rs`, `TurnRecall` in `crates/hq-agent/src/session/mod.rs`, `run_prompt` in `crates/hq-agent/src/session/loop.rs`, the system-prompt gating in `build_memory_context` (`crates/hq-agent/src/builder/prompt.rs`), the log `crates/hq-db/src/memory_recall_log.rs` (`sql/157_memory_recall_log.sql`) |
| Folder allow for a chat (per-chat, eight hours, from the approval card) and the nudge after three approvals | `crates/hq-agent/src/governance/folder_scope.rs` (what a grant may name and cover), `FolderCover` and `OwnerApproval::folder_cover` in `owner_approval.rs`, `owner_decision` in `governed_tool.rs`, `BashSettings::confined_to` in `crates/hq-agent/src/bash_sandbox.rs`, `crates/hq-db/src/owner_folder_grants.rs` (`sql/137_owner_folder_grants.sql`), `approve_folder` in `crates/hq-web/src/notifications_api.rs`, `chat_folders_api.rs`, `apps/hq-web/src/components/chat/ChatApprovals.tsx` and `SessionsPanel.tsx`, "Folder allow" in `docs/security/OWNER_APPROVAL.md` |
| One card for several calls (`run_steps`, and calls made together in one reply). Only the gate's final ask changes; which tools may share a card is `hq_tools::run_steps::batchable` | `crates/hq-agent/src/governance/batch.rs`, `crates/hq-agent/src/session/run_steps.rs`, the outside-agent side `crates/hq-mcp/src/run_steps.rs` and `crates/hq-web/src/oauth/guard/batch.rs`, "One card for several calls" in `docs/security/OWNER_APPROVAL.md` |
| `ask_owner` (1 to 3 questions with options on one card, parks when unanswered, structured answers resume the turn; `owner_ask` is its yes/no alias) | limits and answer checks `crates/hq-core/src/ask.rs`, tool `crates/hq-agent/src/governance/ask_owner.rs`, alias `owner_ask.rs`, table `crates/hq-db/src/owner_asks.rs` (`sql/230_owner_asks.sql`), Inbox `metadata.ask`, `POST /api/asks/{id}/answer` and `/snooze` in `crates/hq-web/src/ask_api.rs`, resume prompt in `crates/hq-web/src/owner_resume.rs`, guidance `ASK_OWNER_GUIDANCE` in `builder/prompt.rs`, "HQ asking on its own" in `docs/security/OWNER_APPROVAL.md` |
| `sign_in_wait` (a sign-in HQ drives waits for the owner's phone: the number shows on an `ask_owner` card, the page is watched and the job carries on) | `crates/hq-agent/src/governance/sign_in_wait.rs`, the page read `crates/hq-tools/src/browser/phone_approval.rs` and `crates/hq-core/src/sign_in_prompt.rs`, "A sign-in that waits for your phone" in `docs/security/OWNER_APPROVAL.md` |
| HQ closing its own cards (the call went ahead anyway, or `ask_owner` `open`/`withdraw`; closing never approves) | `crates/hq-agent/src/governance/card_close.rs`, `crates/hq-db/src/card_withdraw.rs`, "HQ closing a card it no longer needs" in `docs/security/OWNER_APPROVAL.md` |
| Bash sandbox, prompt-injection policy | `crates/hq-agent/src/bash_sandbox.rs`, `crates/hq-agent/src/governance/` (`taint.rs`, `secrets.rs`, `egress.rs`), `docs/security/BASH_SANDBOX.md`, `docs/security/PROMPT_INJECTION.md` |
| Which turn may change HQ itself (the one table: `hq_core::self_management`; listing in `builder/tools.rs`, per-turn denials in `crates/hq-web/src/ws/`, unattended denial in `governance/tainted_calls.rs`) | `crates/hq-core/src/self_management.rs`, `docs/security/TOOL_PROVENANCE.md` |
| Skip permissions (the owner's switch: while on, nothing asks except the two short lists in `hq_tools::skip_rules`). `execute_governed` hands the whole decision to `governance/skip_permissions.rs`; a tool with rules of its own reads `hq_tool_api::skip_permissions::on()`; helpers go through `hq-tools/src/harness_session/skip_cover.rs`. A new refusal or card must ask whether it holds while the switch is on. Only `hq-web/src/skip_permissions_api.rs` turns it on | `docs/security/SKIP_PERMISSIONS.md` |
| Owner approval in chat sessions (`PermissionMode::Default`, `governance.ask_owner`): a call that changes things outside the vault and tasks waits for the owner to approve exactly it in their inbox | `crates/hq-agent/src/governance/owner_approval.rs` (`needs_owner`, `OwnerApproval`), `GovernedTool::owner_decision` in `governed_tool.rs`, wired in `crates/hq-web/src/ws/mod.rs` and `crates/hq-relay/src/native_run.rs`, `hq_db::value_items::approval_gate`, `hq_core::approval_key::args_digest`, `docs/security/OWNER_APPROVAL.md` |

## Rules

- **Execution**: sub-agents run through the unified `spawn_subagents` tool
  (`SpawnSubagentsTool`) over `AgentService` (single, parallel, race and graph
  modes, in process). It is the only sub-agent substrate.
  Agents reach each other through task-thread messages (`session_message_send`); the vault
  mailbox tools `agent_send_message` and `agent_read_inbox` were retired (their names answer with
  where to go instead).
- **Stop lands wherever a run waits.** An await that can be long goes through `unless_cancelled`
  (`session/stream.rs`), which starts nothing once the flag is set. Web chat stops a reply by
  dropping its task instead, so whatever a run starts must end when dropped: programs with
  `hq_tools::output_of_group` (the whole process group), helper rows by `Ledger`'s `Drop`. HQ
  stopping for a restart is not a cancel (`shutdown::is_stopping`). Tests: `session/cancel_tests.rs`,
  `agents/cancel_tests.rs`, `tests/stop_for_restart.rs`.
- **Explorers only look.** A sub-agent with `role: explorer` is built without `write_file`, `edit_file`,
  `file_edit_batch`, `rollback_file`, `todo_write` and `spawn_subagents` (`Trait::ReadOnlyDenied` in
  `agents/service.rs`), whether or not it is confined with `allowed_paths`; the prompt's "you cannot write"
  was the only barrier before. With `allowed_paths` it also has no shell, so on a phone it holds four tools
  (`read_file`, `find_files`, `grep`, `list_dir`). The parent sees only a 200-character preview of each child,
  and reads the rest with `subagent_run_result`. The recipe for reading a repository is the shipped skill
  `repo-analysis` (`crates/hq-tools/assets/skills/repo-analysis/`), reached from `github_clone`'s description.
- **Tool hint**: `crates/hq-agent/src/tool_hint.rs` adds one "Tools that may fit this message (not
  loaded yet; call tool_search to load): ..." line to the per-turn context note when the message
  clearly needs a deferred tool. It ranks with `hq_tool_api::tool_rank`, offline, from the message
  and the not-yet-loaded catalogue only: never usage, history or adoption data, and never the system
  prompt or the tool list (the cached prefix). Keep it that way; a hint that depended on what the
  person had used would break `docs/security/ADOPTION_DATA.md`. Shown and followed hints are
  counted in `hq_db::tool_routing`.
- **Plan note**: `crates/hq-agent/src/plan_note.rs` adds a few lines to the same per-turn note when
  the owner typed an ask with more than one step (decided from the message alone). A quick ask gets
  nothing. It names only tools the session has, never asks for an approval and never goes in the
  system prompt. Only the owner's own planning sessions get it, never a sub-agent or an HQ-started turn.
- **Show note**: `crates/hq-agent/src/show_note.rs` reads the owner's message for an ask to have
  something explained or shown. It adds a note to the same per-turn note and hands over `canvas`.
  When the ask was to be shown and the run would end on words alone, `second_route.rs` asks once
  for the picture and keeps the words already written. A plain explanation is never pushed.
- **Tool pictures.** A tool on `hq_tool_api::pictures::TOOLS` (today `look_at_image`, `office_check`, `host_file`, `canvas_look`, `office_part` and `computer_screen`) returns files
  under `_hq_pictures`; `HqToolAdapter` turns them into `ToolResultContent::image`, the session stashes
  them by call id (`session/tool_pictures.rs`) and `process_tool_results` puts them on the `Tool`
  message's `image_parts`. `limit_for_request` keeps at most four in a request and none from before the
  model last answered in words; the history keeps them. `hq_llm::tool_images::lift` moves them into a
  user turn for chat completions and Responses (the Anthropic wire puts them inside `tool_result`), or
  swaps them for a line of words when `model_sees_pictures` says no. The photos the owner attaches
  follow the same rule on all three wires (the owner's choice of 2026-12-24). Only the native chat registers the
  tool, never the MCP registry. It is in `Trait::UntrustedSource`: a picture can carry words.
- **The front of a chat request stays put.** A provider's cache reads tool schemas, then the
  system message, then the history, so the first byte that differs from the last request costs the
  whole history behind it. Keep what depends on who is behind the turn (typed, helper-driven,
  ask) or on what changed since the last turn out of the system message: the tool count was removed
  for that, and with `context_fold.stable_prompt` the memories, concept matches and the deferred-tool
  list ride in the turn note (without it they still sit at the end of the system message). `crates/hq-agent/src/builder/cache_prefix_tests.rs` builds two turns and
  compares the fronts; add a case there when a new line enters the system message.
  A tool that `tool_search` loads changes that front too. `context_fold.stable_tools` (off by default) leaves
  the list alone: the search answers with the schema and the model runs the tool through `call_tool`
  (`session/loaded_tools.rs`), which the loop turns into the real call before any rule or event sees it.
- **Reading a file by its declarations.** `document_outline` and `read_symbol`
  (`crates/hq-agent/src/coding/ast.rs`) sit on `crates/hq-syntax` (tree-sitter: Dart, TypeScript,
  JavaScript, Rust, Python, Kotlin, JSON, YAML, TOML). They are in the sub-agent toolset
  (`build_inprocess_tools`, `Trait::ConfinedChild`), path-bound like `read_file` in
  `governance/paths.rs`, and an explorer keeps them. `read_symbol` counts as a read for `edit_file`.
  Other languages answer "use read_file".
