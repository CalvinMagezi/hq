# HQ tools, harness sessions and the features built on them

Notes for working under `crates/hq-tools/`, moved out of the root `CLAUDE.md` so an assistant loads them only when it is in this area. The root file has the rules that apply everywhere.

## Entry points

| What | Path |
|------|------|
| Coding-agent runtime (built-in host) | `crates/hq-host/`, `crates/hq-tools/src/agent_host/`, `crates/hq-tools/src/harness_session/`, `docs/AGENT_HOST.md` |
| Task-linked and chat-driven harness sessions | `crates/hq-tools/src/harness_session/mission.rs`, `crates/hq-web/src/session_driver.rs`, `crates/hq-web/src/sessions_api.rs`, "Sessions that work on a task" and "Watching and driving from a web chat" in `docs/AGENT_SESSIONS.md` |
| Device actions (asking the owner's phone to do something: the calendar tools today, contacts and messages next): the pending-action store, the link to the phone, the risk-class table governance reads, the one agent wrapper, the phone routes | `crates/hq-tools/src/device_actions/` (`store.rs`, `link.rs`, `spec.rs` the `DeviceToolSpec` table and `RiskClass`, `fake.rs` the test-support fake domain), `crates/hq-tools/src/calendar/` (the first domain), `crates/hq-agent/src/device_tool.rs`, `crates/hq-web/src/device_actions_api.rs`, `docs/DEVICE_ACTIONS.md`, `docs/CALENDAR_CREATION.md` |
| Lane quotas (what is left of each coding-agent lane's allowance, read on the host that holds the login, stored, with pace; `hq quota`, `lane_quotas`, `GET /api/lane-quotas`, daemon task `lane-quotas`, config `quota:`) | `crates/hq-host/src/quota/` (readers, `host.quota`), `crates/hq-core/src/quota.rs` and `config/quota.rs` (types and config), `HostBackend::quota` in `crates/hq-tools/src/agent_host/` (native and scripted), `crates/hq-tools/src/lane_quotas/` (`mod.rs` read, store, stale fallback and the tool; `crates/hq-tools/src/lane_pace.rs` the pure pace maths, `lane_gate.rs` the spawn gate and the `pressure` that routing reads), `crates/hq-db/src/lane_quota_samples.rs` (`sql/129_lane_quota_samples.sql`), `crates/hq-web/src/lane_quotas_api.rs`, `crates/hq-cli/src/commands/quota.rs`, `tasks_periodic/lane_quotas.rs`, `docs/LANE_QUOTAS.md`. Owner-only data. |
| Asking HQ from an MCP client (`hq_ask`, `hq_ask_result`) | `crates/hq-tools/src/ask.rs` (tools and the `AskRunner` seam), `crates/hq-web/src/ws/ask.rs` (runner, read-only enforcement via the permission preset), `crates/hq-db/src/ask_requests.rs`, `docs/MCP_ASK.md` |
| GitHub without a shell: `github_read`, `github_clone` (a hardened tarball fetch with a base record when neither git nor gh is installed), `github_write` (an `hq/` branch and a pull request for repositories in `github_write.repos`, token `HQ_GITHUB_WRITE_TOKEN`) | `crates/hq-tools/src/github/` (`mod.rs`, `tarball.rs`, `changes.rs`, `write.rs`), `crates/hq-core/src/config/github_write.rs`, `docs/plans/edge-coding-worker.md` |
| HQ Coder jobs from chat: `hq_coder` (start, status, list, steer, stop, retry, feedback, budget; owner's chat only, everything but reading waits for approval), `coder_context` (a worker's only door into the vault: notes linked to its job), one budget and credit cap per job, retries after a kill, the phone and web job controls (`POST /api/coder/{action}`) | `crates/hq-tools/src/github/coder.rs`, `dispatch.rs`, `crates/hq-db/src/coder_jobs.rs`, `crates/hq-agent/src/session/job_budget.rs`, `crates/hq-web/src/coder_api.rs`, `apps/android/.../ui/helpers/CoderJobSheet.kt`, `apps/hq-web/src/components/sessions/OwnRunCard.tsx`, `docs/plans/hq-coder-sprint.md` |
| Sites a chat may fetch without asking (allow a whole site, three approvals in a chat, three chats) | `crates/hq-db/src/fetch_sites.rs`, `fetch_site` in `crates/hq-agent/src/governance/tainted_calls.rs`, `note_site_answer` in `crates/hq-web/src/notifications_api.rs`, `crates/hq-web/src/fetch_sites_api.rs` |
| HQ Coder: the person's own GitHub App by manifest (`hq github connect|status|disconnect`), scoped installation tokens, the repository check, the first-task yes and per-task budget. Owner-only; never a tool or an MCP route | `crates/hq-tools/src/github/app.rs` (manifest, `state`, key store, JWT, tokens), `repos.rs` (scan and flags), `dispatch.rs` (`allowed_repos`), `crates/hq-web/src/github_connect_api.rs`, `crates/hq-cli/src/commands/github.rs`, `apps/android/.../ui/helpers/GithubSheet.kt`, `apps/hq-web/src/components/sessions/GithubConnect.tsx`, `docs/plans/mobile-helpers.md` |
| Shared links summarised into their notes (`enrich_url` on `POST /api/note/create`, daemon task `link-capture`, off with `daemon.link_capture: false`) | `crates/hq-tools/src/link_capture.rs`, `crates/hq-db/src/link_captures.rs`, `crates/hq-cli/src/commands/start/daemon/tasks_periodic/link_capture.rs`, `web_fetch_direct` in `crates/hq-tools-web/src/web/fetch.rs`, `crates/hq-convert/src/ingest/keep.rs` (Google Keep export), `crates/hq-tools/src/collection_tip.rs` (weekly tip, daemon task `collection-tip`, off with `daemon.collection_tip: false`), `docs/plans/link-collection.md` |
| Files the owner is handed (`file_deliver`, the typed `files` entry every export returns, `Exports/<yyyy-mm>/`; exports stay in the vault and are never cache) | `crates/hq-tools/src/deliver.rs`, `crates/hq-tool-api/src/files.rs` (the `files` entry and `Exports/` names), `crates/hq-tools/src/convert.rs` (`confine_to_vault`) |
| Authoring and exporting office files (`office_create`: a native sheet, doc or slides note; `office_export`: xlsx, csv, docx, pptx, pdf into `Exports/<yyyy-mm>/`, with a one-line fidelity statement; `office_open`: an xlsx, docx or pptx HQ did not make becomes an editable note, `crates/hq-tools-office/src/open.rs`) | `crates/hq-tools-office/src/author.rs`, `crates/suite/hq-suite-adapter/src/author.rs`, `crates/suite/hq-suite-xlsx/` (formula safety: `formula_is_safe`), `crates/suite/hq-suite-calc` (`Workbook::formula_parses`) |
| Task verification (HQ completes finished tasks from evidence, measures its own accuracy, `hq verify`) | `crates/hq-tools/src/tasks/verify/` (`pipeline.rs` gather, gate, review, finish and the veto window; `dispatch.rs` the loop behind the daemon task `verify-dispatch`; `collect.rs`, `artifact.rs`, `probe.rs` the evidence; `reviewer.rs`, `canary.rs`; `release_check.rs` the check at handover; `sweep.rs` plan, run, apply and undo; `second_opinion.rs`), `crates/hq-db/src/tasks/` (`verification.rs` verdicts and the guard on the edge into `complete`, `waits.rs`, `rework.rs`, `calibration.rs`, `veto.rs`, `sweeps.rs`, `briefing.rs`, `reverify.rs`, `shadow.rs` and `rollout.rs` the numbers that gate each rollout step), `VerificationConfig` in `crates/hq-core/src/config/tasks.rs`, daemon tasks `verify-dispatch`, `verify-audit` and `verify-briefing`, `crates/hq-cli/src/commands/verify.rs`, `crates/hq-web/src/verification_api.rs` (the owner-only REST routes), `apps/hq-web/src/components/tasks/verification/` and `apps/hq-web/src/lib/verificationApi.ts`, `docs/TASK_VERIFICATION.md`, `docs/plans/task-verification.md`. Owner-only by design: sweeps, audits, vetoes and second opinions are not agent tools and not reachable with any MCP key. |
| Settings and MCP servers from chat (`config_edit`, `remote_mcp_add`, `remote_mcp_remove`: a short allow list of keys, an approval card with old and new, a backup, a load check, no key through a chat) | `crates/hq-tools/src/config_edit.rs` (`KEYS`, `commit`, the list editing), `crates/hq-tools/src/owner_attestation.rs` (the secret the approval layer sets), `approval_note::for_call`, `hq_core::config::protected::is_config_file`, `docs/security/TOOL_PROVENANCE.md`. Adding a key to `KEYS` is a security decision: nothing that widens what HQ may do, reveals a secret or sends the owner's words to a new place. |
| Settings cards in chat (`settings_show` names a card, the app asks `/api/settings/cards/{id}` for its rows, a tap on it is the approval, Undo checks `expect`) | `crates/hq-core/src/settings_cards.rs` (card ids and shapes), `crates/hq-tools/src/settings_show.rs`, `crates/hq-web/src/settings_cards/`, `docs/SETTINGS_CARDS.md` |
| Merging pull requests from chat (`pr_merge`: `check` reads each pull request on a host with its own `gh`, `merge` waits for ONE card that lists every pull request with branch, commit and passing checks; the facts on the card are the host's read, bound into the approval; the card is the allowance, so `agent_host.publish.merge` is not consulted; `never_merge` still wins) | `crates/hq-tools/src/pr_merge.rs`, `approval_note::stored_text` and `stored_note_for`, `pr_merge` in `owner_attestation::ATTESTED_TOOLS` and `needs_owner` in `crates/hq-agent/src/governance/owner_approval.rs`, the host side `crates/hq-host/src/merge.rs`, the helper's own request `crates/hq-tools/src/harness_session/merge.rs`, "Merging from the owner's chat" in `docs/security/PUBLISH.md`. Not a self-management tool (it changes a repository, not HQ), so it has no row in `hq_core::self_management`. |
| Running one command on a connected computer from chat (`host_run`: host, folder and the command as a list of words, no shell; every call waits for ONE card that shows all three verbatim, except the fixed read-only looks in `host_run/probe.rs` (`which`, `--version`, `--help`, `ls`/`cat`/`head` in the folder, `git status|log|diff`, `gh ... view|list|status`) that governance lets through with the same marker in a clean attended chat; the host runs it with its own logins, outside the helper sandbox, with a short environment, a time limit, capped output and secrets replaced) | `crates/hq-tools/src/host_run.rs` (tool, card text `describe`, `refusal`, the marker), host side `crates/hq-host/src/exec.rs` (`host.exec`, in the gate's `ALLOWED` list in `gate.rs`), `HostBackend::exec`, `always_ask_reason` and the marker in `crates/hq-agent/src/governance/` (`tainted_calls.rs`, `governed_tool.rs`), `host_run` in `ZONE_B_TOOLS` and `UNTRUSTED_SOURCE_TOOLS` (what it prints is outside text), "Running a command from chat" in `docs/AGENT_HOST.md`. Runs only with `_hq_native_host_run` equal to the digest of the approved arguments; one approval is one run; the only memory is an `owner_command_grants` row the owner made with "allow this kind here for this chat" for a workspace kind from `host_run/class.rs` (chat, computer, folder, kind, 8 hours; checked by `command_cover` in `governance/owner_approval.rs`). A new refusal belongs in `host_run::refusal` (checked before any card), never only in the host. |
| Self-made tools (`my_tool`: HQ writes a few small files, the owner reads ALL of the code on one card, then HQ runs the tool from chat with no card inside a sandbox with no network on a connected computer; `propose` keeps a draft, `register` is the card, `run`, `show`, `list`, `disable`, `enable`, `remove`; turns itself off after 14 unused days) | `crates/hq-tools/src/my_tool.rs` (tool, `run_on`), `my_tool/make.rs` (`propose`, `register`, `card_text`), `my_tool/hint.rs` (the per-turn line), the digest and limits `crates/hq-core/src/tool_bundle.rs`, the config record `crates/hq-core/src/config/self_tools.rs`, source and device-only use `crates/hq-db/src/self_tools.rs` (`sql/175_self_tools.sql`), the sandboxed run `crates/hq-host/src/tool_run.rs` (`host.tool_run`), the sweep `tasks_periodic/self_tools_idle.rs`, `my_tool` in `owner_attestation::ATTESTED_TOOLS`, `approval_note::stored_text` and `card_limit`, `needs_owner` and `tainted_calls` in `crates/hq-agent/src/governance/`, `docs/security/SELF_MADE_TOOLS.md`. Usage counts never reach a model (`docs/security/ADOPTION_DATA.md`). |
| Helper setup (install the free coding helpers on a connected computer, start their sign-in, know which are ready; `helper_setup` tool, first-run offer, Helpers page panel) | `crates/hq-tools/src/helper_setup/` (`catalog.rs` the fixed commands, `runner.rs`, `service.rs`, `mod.rs`), `HostBackend::run_command`, `crates/hq-db/src/helper_status.rs` (`sql/138_helper_setup.sql`), `crates/hq-web/src/helper_setup_api.rs`, `tasks_periodic/helper_setup_offer.rs` (`daemon.helper_setup_offer`), `apps/hq-web/src/components/sessions/HelperSetup.tsx`, `docs/HELPER_SETUP.md`. The commands are fixed in the catalog; nothing a model or request says becomes a command. |
| Changing the owner's desktop window from chat (`desktop_mod`: `put` writes one data-only mod file on the Mac through the host's `desktop.mod_put` after ONE card that says in plain sentences what the file does and shows all of it; `undo`, `off`, `remove` and `list` ask nobody; `list` never returns a name, label or command from a file) | `crates/hq-tools/src/desktop_mod.rs`, `HostBackend::desk_mod`, host side `crates/hq-host/src/desk_mods.rs`, the checker `crates/hq-mods/`, `docs/DESKTOP_MODS.md`. `put` runs only with the owner-attestation secret (`ATTESTED_TOOLS`); card limit `desktop_mod::CARD_CHARS`. |
| Updating another computer's host from chat (`host_update`: `check`, `status`, and an `apply` the owner approves on a card naming the computer and the version change; the host pulls the signed release itself and rolls itself back, HQ confirms, resumes helpers, leaves an inbox note) | `crates/hq-tools/src/host_update/` (`mod.rs` tool, card and marker, `follow.rs` the follower), `HostBackend::update_call`, host side `crates/hq-host/src/update/`, `crates/hq-cli/src/commands/host_update.rs`, `hq_update::engine::Engine::prepare_binary`, `always_ask_reason` and the marker in `crates/hq-agent/src/governance/`, "Updating a host from chat" in `docs/AGENT_HOST.md`. `apply` runs only with `_hq_native_host_update` equal to the digest of the approved arguments. |
| Sandbox grants (`sandbox_request`: a helper asks HQ for a path, port or host its strict sandbox denies; HQ approves under a task's access profile, asks the owner, or refuses; `hq grants`) | `crates/hq-core/src/grants.rs` (`classify`, the pure decision), `crates/hq-tools/src/harness_session/sandbox_request.rs` (broker, tool, restart), `sandbox_access.rs` (the owner's standing task, repository and starter answers), `crates/hq-db/src/sandbox_grants.rs` (`sql/148_sandbox_grants.sql`), `LaunchRequest.grants` and `agent_host/sandbox.rs::extend_plan`, `crates/hq-cli/src/commands/grants.rs`, `docs/plans/delegated-sandbox-grants.md`, "Asking for sandbox access" in `docs/AGENT_SESSIONS.md` |
| Native task management | `crates/hq-db/src/tasks.rs` (shared write surface: spaces > initiatives > tasks > comments), `crates/hq-tools/src/tasks/` (MCP tools), `crates/hq-web/src/tasks_api.rs` (REST + WS broadcast), `apps/hq-web/src/routes/tasks.tsx` (UI). Tag-based agent routing pushes to `_mailboxes/<tag>/` synchronously via `hq_core::mailbox::notify_tagged_agents`. Archiving for the view (`shelved_at`, `crates/hq-db/src/tasks/shelf.rs`, `tools_shelf.rs`) is display only and separate from `archived_at`, which is a removal: nothing outside a list that asks for `Shelf::Exclude` may read it. Sub-tasks, start dates, soft dependencies and List/Board/Timeline views: `docs/plans/native-tasks.md`. |
| Reminders (`hq reminders`, `remind_*` tools, the daemon task `reminders`, Done and Snooze on the inbox item): a clock time in the owner's zone, a repeat, and a nudge that follows up until answered. No model | `crates/hq-db/src/reminders.rs` (`sql/156_reminders.sql`), `crates/hq-tools/src/reminders/` (`schedule.rs` the pure time rules, `fire.rs` the pass the daemon runs), `crates/hq-cli/src/commands/start/daemon/tasks_periodic/reminders.rs` (`daemon.reminders`), `crates/hq-web/src/reminder_actions.rs` (what Done, Snooze and Dismiss do), `crates/hq-cli/src/commands/reminders.rs`, `RemindersConfig` in `crates/hq-core/src/config/reminders.rs`, `owner.timezone` in `crates/hq-db/src/owner_prefs.rs`, `docs/REMINDERS.md` |
| Routines (`routine` tool: a recurring prompt the owner wrote that asks the model at a clock time and weekdays or every N minutes and answers in the one main chat; one card per make, edit or resume; unique run per rule and planned time, overdue runs fold into one, an optional notes page the rule's own runs read and write, a one-line result per run) | `crates/hq-db/src/routines.rs` (`sql/193_routines.sql`), `crates/hq-tools/src/routines/` (`schedule.rs` pure, `prompt.rs`, `mod.rs` tool and `describe`), the runner `crates/hq-web/src/routine_runner.rs` (`start_driver_turn`) and `close_routine_run` in `crates/hq-web/src/ws/mod.rs`, `routine` in `ZONE_C_TOOLS`, `ATTESTED_TOOLS` and `hq_core::self_management::TOOLS`, `docs/ROUTINES.md`. Watches stay as they are (Telegram and Discord). A routine's answer notifies like a reply (`for_owner`), which is not an `emit`, so the nudge budget does not count it. |
| Web Push and `notify_owner` (`web_push:` config) | `crates/hq-tools/src/notify.rs` (tool), `crates/hq-web/src/web_push/` (VAPID, RFC 8291 encryption, dispatcher, `/api/notifications/push/*`), `crates/hq-db/src/push_subscriptions.rs`, `apps/hq-web/src/lib/webPush.ts`, `apps/hq-web/src/sw.ts`, `docs/WEB_PUSH.md` |
| HQ's identity note (`_system/IDENTITY.md`: what HQ is, can do, is doing, has learned and intends; read in the Notes app through the pinned list, history in `_system/history/identity/`, `identity_note` tool, daemon task `identity-note`, `daemon.identity_note`). Not in any prompt. `learn` is refused after outside text by `identity_refusal` in `hq-agent` governance | `crates/hq-tools/src/identity_note/`, `PINNED_SYSTEM_NOTES` in `crates/hq-web/src/vault_api.rs`, `crates/hq-cli/src/commands/start/daemon/tasks_periodic/identity_note.rs`, `docs/IDENTITY_NOTE.md` |
| Note provenance, review state and the task activity view | `crates/hq-db/src/provenance.rs` (tables `note_provenance`, `note_review_events`), `crates/hq-tools/src/provenance.rs` (who is calling, the `Recorder`), `crates/hq-tools/src/vault/review.rs` (`note_review`, `note_provenance`), `crates/hq-tools/src/tasks/activity.rs` (`task_activity`), `crates/hq-web/src/tasks_api.rs` (REST), `apps/hq-web/src/components/tasks/TaskActivity.tsx` and `InitiativeBriefing.tsx` |
| Context packets (source-linked vault excerpts, built from a task id, with provenance and gaps) and their evaluation | `crates/hq-memory/src/context_packet.rs` (`build_packet`, `verify_citations`), `crates/hq-memory/src/context_task.rs` (the task record and its sources), `crates/hq-tools/src/vault/context.rs` (`context_packet`), `crates/hq-memory/tests/context_packet_eval.rs` (`cargo test -p hq-memory --test context_packet_eval`), `docs/architecture/vault-context-packets.md` |
| Skills HQ ships (`hq skills sync`, `skills.builtin.off`): embedded in the binary, kept in the vault at every start, always loaded from the embedded text | `crates/hq-tools/src/skills/builtin.rs`, `crates/hq-tools/assets/skills/`, `crates/hq-core/src/config/skills.rs`, "Skills HQ ships" in `docs/SKILL_FLYWHEEL.md` |
| Skill evidence, outcomes and fixtures (`hq skills evidence`) | `crates/hq-db/src/skill_invocations.rs`, `skill_outcomes.rs`, `skill_evidence.rs`, `crates/hq-tools/src/skills/fixtures.rs`, `evidence_proposal.rs`, `crates/hq-cli/src/commands/skills_evidence.rs`, `docs/SKILL_FLYWHEEL.md` |
| The notes check as a service and a tool (`hq_tools::vault_health`: scan, store, ignore, read back; `vault_health`: read-only, one note or all; the write tools' `warnings` for links that lead nowhere) | `crates/hq-tools/src/vault_health.rs`, `crates/hq-tools/src/vault/health.rs`, `crates/hq-tools/src/vault/write.rs` (`link_warnings`), `hq_vault::health`, `docs/VAULT_HEALTH.md`. Not in the Spark allowlist: it reads every note. Repairs are never a tool: applying, undoing, the daemon's own pass and the Inbox answers are `hq_tools::vault_repair` (layer 19, because it records HQ's upkeep and forgets a removed note), reached only from the owner's routes, the CLI and the daemon. The Inbox note and offer (`vault_health` source, Upkeep topic, device-only) are `vault_health::inbox_items`; `daemon.vault_auto_fix` or the owner's yes (`owner_prefs` `vault.auto_fix`) lets the daemon do the certain fixes, and `auto_fix_braked` stops it once more than one in twenty of its runs has been undone. |

## Rules

- **Coding-agent runtime**: long-lived coding agents (Claude Code, Codex, Cursor,
  Pi, OpenCode, Copilot CLI, Kimi, Qwen, Antigravity) run in HQ's built-in host
  (`hq host`, crate `hq-host`). General-purpose agents (Hermes, OpenClaw) run
  there too as a second harness category
  (`crates/hq-tools/src/harness_session/category.rs`): every session has a
  `purpose` (`code`, `monitor`, `research`, `review`, `general`), a
  general-purpose agent refuses `code`, a monitor or reviewer never moves its
  task, and any session given sessions to `observe` (at spawn, or at run time with
  `harness_session_subscribe`) hears their finished turns, blocks
  and exits through the task-thread messages the supervisor delivers. They get
  no HQ token. The **Agentic Stack** (`stack:` config,
  `crates/hq-tools/src/harness_session/stack.rs`, daemon task `stack-dispatch`,
  `hq stack`) names such agents as specialists that pull the tasks assigned to
  them and run each as one one-shot job (`hermes chat --oneshot -q "<brief>"`); the
  process ending puts the task into review (`mission::Event::RunEnded`). A pane
  whose process ended counts as gone (`AgentInfo::exited`). "General-purpose
  agents" in `docs/AGENT_SESSIONS.md`, plan in `docs/plans/agentic-stack.md`. `crates/hq-tools/src/agent_host/`
  (to be renamed) holds the client: `NativeBackend` talks to the host on this
  machine, or to one on another machine over SSH through a key pinned to
  `hq host gate`. Agents run in a process sandbox whose profile is
  `agent_host.sandbox.profile`: `open` (default) walls off HQ's own files (host tokens, `~/.hq`, the vault's `_data`,
  the config file and `*.env` beside it; the vault folders HQ loads, such as `_system` and
  `skills`, are read-only), other processes' environments, other Claude accounts and
  credential stores unless `hide_credentials: false`, and leaves the rest of the machine and
  its network to the agent;
  `strict` adds an egress allowlist and read and write allowlists (`crates/hq-host/src/sandbox.rs`).
  `hq host join` / `hq host add` / the `host_add` tool pair a machine.
  `harness_session_*`, the read-only `host_list`/`host_agents`/`host_read`
  tools and `host_send` sit on top. The host sends state changes as events; the
  supervisor treats an unreachable host as "unknown" (never "exited"), and alerts
  when an agent blocks. A coding agent's trust dialog defaults to "No, exit", so
  blocked launches are reported, never auto-answered. Setup, security model and
  pairing a machine: `docs/AGENT_HOST.md`, `docs/JOIN_A_MACHINE.md`.
- **The owner hears from HQ, not from helpers.** A helper a chat drives wakes that chat when
  it blocks; the owner's inbox gets an item only if the prompt outlives
  `agent_host.driver_grace_minutes` or nobody drives the session
  (`session_supervisor/alerts.rs`, `raise_unanswered`). The owner can silence a topic
  (helpers, tasks, tips, upkeep, email) or pause them all (`hq_db::inbox_prefs`,
  `/api/notifications/silences`): silenced items still land in the inbox, with no push, no
  phone notice and no badge count. A source nobody listed is HQ's own topic, which can never
  be silenced, so a new kind of approval is never hidden by accident.
- **Capabilities and the adoption digest**: `crates/hq-tools/assets/capabilities.yaml` lists what
  HQ can do in the person's words; `hq_tools::capabilities` resolves it against the install (model
  key, OCR, `gws`, registered tools) and what the owner's sessions used. It feeds the empty chat's
  chips (`GET /api/capabilities`, web and Android), a short usage-free "Things you can offer"
  block in the owner's own sessions, and the weekly device-only `adoption-digest` daemon task
  (`crates/hq-cli/src/commands/start/daemon/tasks_periodic/adoption_digest.rs`, queries in
  `hq_db::adoption`). `hq adoption` prints the same report and `hq offers replay` runs the phase 2
  offer detectors (`hq_tools::capabilities::offers`) over past chats, counts only
  (`crates/hq-cli/src/commands/adoption.rs`); `scripts/phone-hq.sh` reads both from a phone over the bridge
  (`GET /api/adoption`, `GET /api/offers/replay`, `crates/hq-web/src/adoption_api.rs`) with a device token.
  A reply in the web or phone chat may carry one offer (`chat_messages.meta.offer`, chosen on the
  device by `offers::for_turn`, answered through `POST /api/offers/answer`,
  `crates/hq-web/src/offers_api.rs`, kept in `hq_db::offers`); the model never sees it. When no rule fires and the turn worked on a task, `hq_tools::capabilities::next_step` may offer one next step by comparing the task with invented examples (`assets/next_step_examples.jsonl`) through the on-device embedder; no language model takes part. The
  "Now" suggestions while the chat is idle (`GET /api/suggestions/now`, `crates/hq-web/src/now_api.rs`, ranker `capabilities/now.rs`, feedback `hq_db::now_suggestions` in `offer_log`, reads `hq_db::tasks::now`; `docs/plans/offers-later.md`) are quiet by default: at most two, none at night or when nothing is pending, and every rule is a test.
  The
  `due-reminders` daemon task reminds about tasks made in chat. A new catalog tool must be registered (`crates/hq-mcp/tests/capability_catalog.rs`).
  Plan: `docs/plans/simple-hq.md`. Off with `daemon.adoption_digest: false`.

- **Argument checks are opt-in**: a tool that returns `true` from `HqTool::checks_arguments` has its
  arguments checked against `parameters()` before `execute` (`hq_tool_api::arg_check`), through
  `validate_and_execute`, which the MCP gateway and native sessions both use. A wrong, missing or
  mistyped argument gets a specific error with the closest real name and the call shape; `"5"` for 5 is
  fixed. Opt in only when the schema lists every argument `execute` reads: one it does not list is
  refused. Runtime `_hq_*` keys are never checked. Today: `session_search`, `tool_output_read`.

## Skills and document generation (optional)

HQ has its own markdown skills under `.vault/skills/`, validated by
`hq skills validate` and loaded into HQ sessions by hint match (see
`crates/hq-tools/src/skills/`). Skill self-improvement is one mechanism,
`hq_agent::skill_review`: after a session with enough tool calls, one LLM call
proposes up to three edits to skills HQ minted or the owner adopted
(`hq skills adopt|unadopt <name>` sets `managed: true`). Edits go through
`hq_tools::skill_edit`, are scanned for instruction overrides and opaque
payloads, and are audited in `skills/_audit.jsonl`. `hq skills revert <name>`
restores the newest archive and `hq skills history <name>` prints the trail.
A change goes live on its own when `hq_tools::skills::widening` and `security_flags` find nothing
and its fixtures pass (the session's taint no longer holds it); one that widens a skill waits in
`skills/_proposed/` as a Needs you request (`hq_agent::skill_review::hold`, source `skill_hold`),
and `hq skills triage` re-screens what an older version held. `governance.skills_write_approval`
(default off) stages every change for `hq skills approve|reject <name>` or that request.

Skill evidence and tests: `skill_invocations` records the skill hash, task, purpose and
outcome of every load (ids and fixed values only, never prompt or document text),
`hq_db::skill_outcomes::settle` scores outcomes from observable acceptance rather than the
session exit, and `skills/<name>/fixtures.yaml` holds regression fixtures that gate edits. See
`docs/SKILL_FLYWHEEL.md`.

Document generation (docx, pptx, xlsx, pdf) is optional and depends on external
skills you install yourself. Brands are vault content, not a compiled-in list:
`hq_convert::brand::discover_brands` scans `Notebooks/Projects/*/Branding/` at
call time, so `brand_assets_list`, `brand_assets_add` and the `brand` parameter
of `convert_from_markdown` offer only the brands registered in that vault. Add
one with `Notebooks/Projects/<Name>/Branding/brand.yaml`.
`hq_convert::brand::BrandKit` (`crates/hq-convert/src/brand.rs`) resolves a brand
and `outbound.rs` uses it to pick a per-brand pandoc reference doc. The
`prose_lint` tool (`crates/hq-tools/src/prose_lint.rs`) is a mechanical check for
AI-sounding prose (`hq_core::prose_quality::SlopDetector`).
