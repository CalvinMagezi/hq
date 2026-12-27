# The web server and its auth

Notes for working under `crates/hq-web/`, moved out of the root `CLAUDE.md` so an assistant loads them only when it is in this area. The root file has the rules that apply everywhere.

## Entry points

| What | Path |
|------|------|
| claude.ai connector (`mcp_connector:` config, OAuth for claude.ai and Claude Code, `hq connector`) | `crates/hq-web/src/oauth/` (server, consent API, `guard.rs` for approvals, rate limit and call log), `crates/hq-db/src/mcp_connector.rs`, `crates/hq-mcp/src/gateway.rs` (`connector_confirm_tools()`), `apps/hq-web/src/routes/connect.tsx`, `docs/CLAUDE_CONNECTOR.md`, `docs/plans/claude-connector.md`; the whole path from the forwarder to the door is `crates/hq-web/src/tls/tests/chain.rs`, and the real-account run is `docs/plans/native-bridge/w6-claude-run.md` |
| What HQ remembers, for the owner's apps (`/api/memory`: list and search, one memory, edit, pin, standing, not-useful, forget, export). Owner-only: a test reads `hq-tools`, `hq-mcp` and `hq-agent` and fails if any names these routes or `memories_owner`; Lite serves none of it (not in `LITE_API`) | `crates/hq-web/src/memory_api.rs`, `crates/hq-db/src/memories_owner.rs`, `hq_memory::forget`; the page is Settings, What HQ remembers (safety group, not the bar): `apps/hq-web/src/components/settings/MemoryView.tsx` (the screen), `MemorySection.tsx` (loads and runs each change), `apps/hq-web/src/lib/memoryApi.ts`, `apps/hq-web/src/routes/settings/memory.tsx` |
| The Lockbox screen (`/api/lockbox`: what is in it, put in, remove, on and off, shut and open, take a permission back). Owner-only and never answers with a value: `tests/lockbox_stays_with_the_owner.rs`. Rules in `docs/security/LOCKBOX.md` | `crates/hq-web/src/lockbox_api.rs`; Stop everything shuts it (`shut_lockbox`) |
| Stop everything: the owner's one control that takes back every computer permission, declines waiting requests, ends sandbox-off approvals and stops helpers (`POST /api/stop-everything`, `hq stop-everything`). Owner-only: a test reads `hq-tools`, `hq-mcp` and `hq-agent` and fails if any names it; Lite serves none of it. Rules in `docs/security/OWNER_APPROVAL.md`, "Stop everything" | `crates/hq-web/src/stop_everything.rs`, the `revoke_every` and `end_all` functions in `hq-db` (`owner_command_grants`, `owner_folder_grants`, `folder_grants`, `sandbox_grants`), `value_items::waiting_requests` |
| Per-desk spending cap and the two Sign-off items that are not approvals (a desk at its cap: Raise or Stop; a pairing request: informs, opens the desktop). Owner-only: a test reads `hq-tools`, `hq-mcp` and `hq-agent` and fails if any names the cap writers; Lite serves none of it | `crates/hq-web/src/desk_cap_api.rs`, `crates/hq-web/src/pairing_pending.rs`, `crates/hq-db/src/desk_caps.rs`, `crates/hq-tools/src/desk_cap.rs`, `apps/hq-web/src/components/notifications/SignOffItem.tsx`, `docs/security/DESKTOP.md` section 12 |
| Steering: a message sent while a reply runs reaches it at its next step (`steer_accepted`, `steer_applied`; saved only when the session takes it; a steer the reply never took starts its own reply; Stop keeps it unanswered). Files, edits, off-the-record and `hq_ask` replies still wait for the end | `crates/hq-web/src/ws/steer.rs`, `AgentSession::steer` and `SessionEvent::Steered` in `hq-agent` and `hq-core`, `apps/hq-web/src/lib/chatEvents.ts`, `ChatOutboxSender` in `apps/android/.../data/ChatOutbox.kt` |
| The autonomous pipeline (a driven builder on an `hq/*` branch: review on a detached worktree, two fix rounds, publish, PR watch; merges never). Scope is a job card, else a repository the owner granted (`scope.rs`, the computer names the origin); an exit without `report_done` is reviewed only when its worktree shows committed work (`exit.rs`); a review nobody's pipeline owns is matched to its builder or wakes the chat once (`advisory.rs`); a push that waits for the owner or fails for a passing reason is retried, not parked (`publish.rs`); a review or fix no agent or computer can take now waits up to a day (`later.rs`). Taskless builders are out of scope: `docs/techdebt/pipeline-taskless-builders.md` | `crates/hq-web/src/session_driver/pipeline.rs` and `pipeline/`, `crates/hq-web/src/session_driver/chain.rs`, tests in `pipeline/tests.rs` |
| `/mcp` in the 2026-07-28 protocol and the older ones (headers, `server/discover`, status codes), and approvals as MCP tasks: a task runs only on a signed approval spent once, only for the grant that made it, and only while that client asks | `crates/hq-web/src/mcp_http.rs`, `mcp_modern.rs`, `oauth/guard/tasks.rs`, `crates/hq-db/src/mcp_tasks.rs` |
| Web and MCP auth, origin guard | `crates/hq-web/src/auth.rs`, `crates/hq-web/src/origin.rs`, `docs/security/WEB_AUTH.md` |

## Rules

- **Three places.** A person has Notes, Chat and Inbox, and each is on the bar (Topics is on it too
  where topics exist; `placesFor`, `Place.bar`); Lite's bar is Notes and Inbox. The Inbox shows only
  what is stopped on the owner and a few lines of what happened; the chat carries no away card and
  no Needs-you pill.
  Tasks and Helpers are where HQ and its agents work: they keep their pages and addresses and
  open from an Inbox item, a chat card, search or Settings, never from the bar
  (`BAR_PLACES` in `apps/hq-web/src/lib/routes.ts`, `Place.bar` in the Android shell). Do not
  add a place to the bar for something only agents use. Plan: `docs/plans/three-places.md`.
