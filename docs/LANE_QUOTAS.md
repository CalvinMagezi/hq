---
audience: build
order: 70
summary: "Reading what is left of each coding agent lane's allowance."
updated: 2026-11-19
---

# Lane quotas

What is left of each coding-agent lane's allowance (Claude, Codex, Copilot, agy, Cursor, and
any private gateway you add), read per machine and shown in one place.

## How it works

The login lives on the machine the agent runs on, so that machine's host reads it and HQ asks.
A credential never crosses the gate and never reaches a model. HQ may run on a phone and
still show the readings of a laptop it is paired with.

- The host answers `host.quota` (`crates/hq-host/src/quota/`). Readers run side by side, each
  with a timeout, and the host caches a reading for 60 seconds so repeated asks do not
  hammer a vendor.
- HQ asks every configured host, reachable or not (`crates/hq-tools/src/lane_quotas/`). Every
  reading with a real source is stored in `lane_quota_samples` (35 days).
- A host that cannot be reached, or a lane it cannot read now, gives back the last stored
  reading marked `stale`, with its age and the reason. A lane with nothing stored is
  `unknown`. Unknown is never shown as zero.

## Where each lane is read from

| Lane | Source | Notes |
|------|--------|-------|
| `claude` | The login Claude Code keeps, sent to Anthropic's usage endpoint | Five-hour and weekly windows |
| `codex` | The newest local session log with a `rate_limits` block | No log yet means unknown |
| `copilot` | The premium allowance of each account `gh` is logged in to | An unmetered account has no allowance to show |
| `agy` | `agy -p /quota` | One window per limit |
| `cursor` | `cursor-agent about` | Names the tier only: Cursor's CLI shows no usage figure, so the lane is unknown with that reason |
| `opencode`, `pi`, `kimi`, `qwen`, `hermes` | None | No balance API; spend is in HQ's own ledger (`hq usage`), so the lane is unknown |
| A profile with `quota.command` | Your command | See below |

## Pace

For a window with a used percentage and a reset time, HQ works out how much of the window had
gone when it was read and projects use to the reset (`projected_percent`). The start is
inferred: five-hour and weekly windows have those lengths, monthly, credit and dollar windows
begin one calendar month before the reset. The status is `on_pace`, `over_pace` (projected at
or above `quota.warn_percent`) or `over_pace_hard` (at or above `quota.block_percent`). A
window read less than 5 percent into its length is projected as if 5 percent had gone, so one
early request does not look like a runaway.

Each window also carries `warn` and `block` flags: its used percentage is at or above those
thresholds. A window that reset after it was read is marked `expired` and flags nothing.

## Asking

- `hq quota [--json] [--refresh] [--lane x] [--host y]` prints a table; windows at or above
  the warn line carry `!`, at or above the block line `!!`.
- `GET /api/lane-quotas?host=&lane=&refresh=` with the usual owner auth.
- The read-only tool `allowance {view?: "lanes", host?, lane?, refresh?}` (was `lane_quotas`).
- `hq doctor` lists lanes with no reading and the reason.

Without `refresh`, a stored reading younger than `quota.interval_minutes` is used and no host is
asked. The daemon task `lane-quotas` samples every `quota.interval_minutes`.

## Config

```yaml
quota:
  enabled: true          # off: nothing is read or asked
  interval_minutes: 10
  warn_percent: 80
  block_percent: 95
  lanes:
    codex: false         # turn one reader off
```

Turn the sampler off with `quota.enabled: false`.

## A private gateway

Add a `quota` command to a harness profile. It runs on the host, without a shell, and prints
one JSON object on stdout:

```yaml
agent_host:
  harness_profiles:
    gateway:
      base: claude-code
      quota:
        command: ["/usr/local/bin/gateway-usage", "--json"]
        timeout_secs: 10
```

```json
{"account": "team", "windows": [{"label": "month", "kind": "dollars", "used_percent": 12.5,
  "resets_at": "2026-12-01T00:00:00Z"}]}
```

The command does not set the lane or the source. Print no credential: the account is a label.

`host_overview` (`docs/AGENT_HOST.md`) shows these readings next to each host's reachability and
agents, with a `status` per row (`available`, `stale`, `not_exposed`, `check_failed`), under a
per-host time limit.

## What HQ does with a reading

**Spawn gate.** `harness_session_spawn` reads the stored reading of the lane it is about to start on
(the host the session runs on; no host call, no network) and takes its worst window that has not
reset. A harness maps to its reader lane (`claude-code` to `claude`, `github-copilot` to `copilot`,
`antigravity` to `agy`, `codex`, `cursor`; a profile with `quota.command` is its own lane; a profile
without one shares its base's lane; anything else has no lane and is never checked).

- Used percent at or above `quota.block_percent`: the start falls through the profile's `fallback`
  list, each lane checked the same way, and `fell_back.reason` names the window, percent and reset.
- Every lane blocked, or no fallback: the start still goes ahead on the lane asked for, with
  `quota_warning`. HQ never refuses: the vendor is the one to refuse, and a stale or wrong reading
  must not strand someone who chose the lane.
- At or above `quota.warn_percent`: a normal start with `quota_warning`.
- Unknown, missing, or older than twice `quota.interval_minutes`: no block. An old reading may warn,
  marked `stale: true`.
- `quota.enabled: false` or `quota.lanes.<lane>: false`: no check.

**Routing.** A start that names no agent (`harness: auto`, `harness_session/choose.rs`) also reads these
readings. A lane whose fresh reading says its allowance runs out before it resets goes behind the
agents that do not, so the week is spent across the fleet and not on one lane. That is a budget
window (week, month, credits, dollars) whose projected use reaches `quota.warn_percent`, or a
five-hour window already at that line (using a burst window fast is what it is for). The owner's
`agent_host.routing` order still decides among lanes in the same state, a stale or unknown reading
moves nothing, and when every lane is under pressure the order stands. The reason of the choice
(`reason`, `skipped`) says which lane was passed over and why.

**Under a charter** (`docs/security/CHARTERS.md`) the pace is the owner's, with a reserve. A five-hour
window is free up to `quota.block_percent`. A week or month is pressed when its projected use reaches
`quota.warn_percent` minus `charters.allowance.owner_reserve_percent` (default 15), so the owner always
has some left; `charters.allowance.pace_to: block` moves the line to `block_percent` minus the same
reserve. Nothing here refuses a start: a pressed lane goes behind the others, and when work waits for
a lane it is queued with a wake at the earliest reset HQ can read (`choose::next_opening`), told to
the owner once. There is no dollar governor.

**Driver prompt.** It tells the driver to call `allowance` before choosing a lane or moving a failed
turn. No balance is put in the prompt.

**Alerts.** After each sample the `lane-quotas` task looks at each live lane's worst open window. When
it first reaches `quota.warn_percent` it puts one item in the owner's inbox (topic `upkeep`, source
`lane-quota`) naming the lane, percent, reset and pace; at `quota.block_percent` one more. The edge is
kept in `lane_quota_alerts` per host, lane, window, level and reset time, so it does not repeat across
passes or restarts until the window's reset time (cut to the minute, so seconds of jitter do not
count) changes. An item that was dismissed or expired is not raised again for the same window, and a
failed write of the edge raises nothing and is retried on the next pass. A window with no reset time raises nothing.
These items are device only: no web push, like the adoption digest.

## Privacy

Readings are owner-only. They are kept in the local database, shown to the owner by the CLI and
the web app, and returned by `allowance` to a session the owner drives. They are not put into
a model's prompt by HQ, not pushed, and not sent to a third party. The driver prompt names the tool and
carries no figure; the alert item stays on the owner's devices.
