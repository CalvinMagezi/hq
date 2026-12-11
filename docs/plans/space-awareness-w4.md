# Space awareness W4: an identity for a desktop agent pane

Status: proposed (2026-12-11), phase 1 of workstream W4 in `docs/plans/space-awareness.md`. Design
only, no code. It depends on no other workstream and touches neither `presence.rs` nor `space_events.rs`.

## The gap

A shell opened in the desktop app gets only `HQ_PANE` (`hq-desktop/src/terminals/session.rs`,
`env_for`). If the owner runs `claude` in it, the registry has no row, there is no session secret, and
`agent_message_send` and `team_roster` (`hq-tools/src/a2a.rs`) cannot see it. Every session with an
identity today was launched by HQ, which wrote a row, minted a secret in `hq_db::session_tokens` and
gave the agent an MCP config at launch.

## 1. Who creates the row, and when it is settled

The HQ daemon creates it. It owns the database and the MCP gateway, and a headless host has no
desktop app at all. `hq-host` has no database dependency and should not gain one. The desktop app
stays a display, as `hq-desktop/CLAUDE.md` describes it.

A small reconciler in the daemon reads the host's `agent.list` (the same call `agent_host/native.rs`
already makes) every few seconds. It is idempotent and keeps no state of its own. For each pane that
the host reports with a detected agent kind and that no HQ launch owns, it makes sure there is
exactly one running row:

- Created on first detection: `harness` is the agent kind, `label` the pane name, `cwd` as reported,
  `host` and `agent_name` from the placement, `purpose` code, `parent_session_id` empty,
  `spawn_depth` 0, no task. A pane that HQ launched has a row already and is skipped, which is
  recognised by an existing running row for the same placement.
- Origin: a new constant `ORIGIN_DESKTOP = "desktop"`, set with `set_origin` in the same call. It
  counts against no cap (`count_running_with_origin` only counts `mcp`, `ask` and `connector`) and
  nothing branches on it except display.
- Dedup key: the running row with the same `(host, agent_name)` placement. The reconciler looks it up
  before inserting, and a unique partial index on running desktop rows is added so a race between two
  sweeps fails instead of duplicating.
- Settled when the pane leaves the list, when its process exits, or when the detected kind changes
  (the owner quit `claude` and started `codex`: the old row is settled, a new one is made, so a
  roster entry never claims the wrong agent). Settling revokes the session secret (section 2).
- A pane that sits at its shell prompt with no agent has no row. A row appears only once detection
  names an agent, and goes when detection stops naming one.

Restarts. The reconciler's only input is the host's live list and the registry, so a daemon restart
changes nothing: the next sweep finds the rows already there. A desktop restart changes nothing
either, since panes live in the host. A host restart restarts every pane (`resume_awaiting`), which
get new pane tokens and new processes: their rows are settled on the first sweep after the old
placement disappears, and new rows follow on first detection. Orphans are closed by one rule: any
running `desktop` row whose placement the host does not list, after two consecutive sweeps (so one
slow reply does not kill rows), is settled. An unreachable host settles nothing.

## 2. How a pane proves who it is

Reuse the pane token through the host. Every host pane already holds a random secret in
`HQ_HOST_TOKEN` and the run directory in `HQ_HOST_DIR` (`PANE_TOKEN_ENV`, `RUN_DIR_ENV`). The host's
pane socket accepts it for `agent.report` only, and `confine_to_pane` in `hq-host/src/server.rs`
fills in the pane's own name and refuses any other. The proposal adds one more method to that
allowlist, `agent.session_credentials`, with the same confinement: the name always comes from the
token, a named other pane is refused. It returns the HQ MCP address and the session secret that the
daemon stored for that pane's row.

The secret is the existing kind: the daemon mints it with `session_tokens::mint` when it creates the
row, hands it to the host for that pane name (the host already stores a per-name MCP file in its run
directory, `hooks::write_mcp_config`, and serves it only to that name), and the gateway resolves it
with `session_for_token` and sets `_hq_caller_session` itself. The model never names a session. This
is why not a bare pane token to the gateway: the gateway cannot verify `HQ_HOST_TOKEN`, only the host
can, and teaching the gateway the host's secrets would widen both.

What an already-running agent can use. The agent started with no `--mcp-config`, so launch flags are
gone and are not coming back.

| Kind | Route that works now | Not possible |
|------|----------------------|--------------|
| any (claude, codex, copilot, opencode, pi, ...) | The `hq` CLI from the agent's shell: `hq space status`, and a thin `hq a2a send`, call the gateway with the credentials the host returns for this pane. Works because every agent can run a shell command. | The agent does not see these as native tools, so it must be told (the `hq space` hook text, W3, or the owner) |
| claude | `claude mcp add` can write a config for the next start. Whether a running session re-reads it is not documented to us. | A guarantee that a live session picks up a new server without a restart: treat as no |
| codex, copilot, opencode | Same: config for the next start only. Env cannot be changed in a running process. | Injecting the secret into the agent's own environment |
| pi, antigravity, hermes | The CLI route only. These have no per-run MCP route even for HQ launches (`session_mcp.rs`). | Native MCP tools |

So the honest result for W4 is: an attested identity through the CLI for every kind, native MCP tools
only after a restart, and a restart is not forced. A later step may offer "restart this agent with
HQ tools" (the host can resume with launch flags, as it does for HQ launches), but it needs the
owner's click and is out of this slice.

## 3. Threat model

Defended: a model naming another session in arguments (the gateway strips `_hq_*` keys the model sent
and sets its own, per the root rule); a peer forging a sender (a peer needs the other pane's secret,
which the host serves to that pane's token only, and which the database stores as a hash); a pane
using a token after its agent is gone (settling revokes it, and `session_for_token` already stops at
a non-running row); one pane asking the host for another's credentials (`confine_to_pane`).

Not defended: a malicious process of the same user. It can read `/proc/<pid>/environ` on Linux for
processes it owns, `ps eww` or `sysctl KERN_PROCARGS2` on macOS for the same user, and the run
directory is mode 0700 for that same user. Such a process can read `HQ_HOST_TOKEN` and become that
pane. It can also read `~/.hq/config.yaml` and the database. This is the same boundary as today:
an HQ-launched claude holds its secret in a file in that run directory and an agent started with
`HQ_SESSION_TOKEN` carries it in its environment, readable the same way. The new scheme accepts no
more than that: the pane secret is in the pane's environment already, and the credentials are
served only against it. Defence against hostile same-user code is the
sandbox (`hq-sandbox`, `agent_host.sandbox`), not this scheme. Desktop panes are the owner's own
shells, so they are less confined than HQ launches, which raises the cost of a prompt-injected agent
in a desktop pane. That is why the slice below is read-only.

A row for a desktop pane carries no authority a launch row has: no task, no parent, no budget, and
`authorize_with` still needs a shared task or team, so before W5 it can be seen in `team_roster` but
cannot message anyone outside its own (empty) team.

## 4. The smallest slice

Goal: a desktop agent pane appears in `team_roster` and calls `space_status` with an attested
identity. Read-only, no messaging.

| File | Change |
|------|--------|
| `crates/hq-db/src/harness_sessions_registry.rs` | `ORIGIN_DESKTOP`; `find_running_by_placement`; `settle_desktop_missing(live)`; a partial unique index on running desktop placement (migration in the crate's usual place) |
| `crates/hq-tools/src/harness_session/desktop_adopt.rs` (new) | The reconciler: `reconcile(db, listed_panes)` creates, settles and mints or revokes. Pure over its input, so tests need no host |
| `crates/hq-tools/src/agent_host/native.rs` | Call `reconcile` from the existing host poll with `agent.list` output; hand credentials to the host (a new `agent.set_session_credentials`, gate-allowlisted as owner-only like `agent.set_detect`) |
| `crates/hq-host/src/server.rs`, `hooks.rs` | Pane-token method `agent.session_credentials` through `confine_to_pane`; reuse `write_mcp_config` and `session_endpoint` to store and read the per-pane file |
| `crates/hq-tools/src/space_status.rs` (new), registered in `hq-mcp/src/registry.rs` | Read-only tool: the caller's space from presence, attributed to `_hq_caller_session`. Without a caller it refuses |
| `crates/hq-cli/src/commands/space.rs`, `host.rs` | `hq space status` fetches credentials with `HQ_HOST_TOKEN` and calls the tool; quiet and a no-op outside a host pane |
| `changelog.d/desktop-pane-identity.added.md`, `docs/techdebt/` if a shortcut is left | Required by repo rules |

Tests that prove it:

1. `reconcile` creates one running `desktop` row for a listed claude pane, and a second sweep over the
   same list creates none (no duplicates). Daemon restart is the same test with a fresh `reconcile`.
2. A kind change in the list settles the old row, revokes its secret, and creates a new one.
3. A pane that disappears is settled only on the second missing sweep; an unreachable host (a failed
   listing, not an empty one) settles nothing.
4. An HQ-launched placement is never adopted a second time.
5. Host: `agent.session_credentials` with pane A's token returns A's credentials; naming pane B in
   the params is refused (`forbidden`), and a token for no pane gets nothing. This is the test that a
   caller cannot claim another pane.
6. Gateway: a call with pane A's secret and `_hq_caller_session: "<B>"` in the arguments reaches
   `space_status` as A (the key is overwritten, extending the existing stripping test).
7. `team_roster` called by a desktop session lists that session as `you`, harness and origin shown.
8. After settle, the old secret no longer resolves.

Open before phase 2: whether the daemon's host poll already runs on a timer (`native.rs`, `agent.list`),
and where the index migration belongs.
