# Host state tools: HQ reads how any device is doing

Status: plan, 2026-12-21. Nothing here is built. Slices are at the end, each one pull request, each
waits for the owner's yes.

## Problem

HQ cannot answer "how is the battery on the A32?" or "is the laptop low on disk?" from the machine
it is running on. Asked on 2026-12-21, the phone said the `native` host was unreachable with
`operator token: No such file or directory`, showed `facts: null` for it, and had no battery level
for itself. Of the other machines, one computer answered with no facts, two returned facts that were
32 minutes old, and one was a stale entry that refused the connection.

The owner's phone is the hub. HQ lives on a battery, and the night read, the hub failover, the
placement score and the low-disk playbook all want to know the state of the device they run on. Today
they know it for computers only, and only when a host answers.

## Value (for the owner, not for users)

- HQ stops being blind about its own home. "Why is HQ slow", "will the phone last the night",
  "which machine should take this build" become one read instead of a guess.
- The hub failover (`docs/plans/hub-follow-and-failover.md`) and the night read (`night.rs`) stop
  relying on a sysfs read nobody has checked on the A32.
- Other agents (Codex, Claude Code, Gemini) can ask HQ before they start a heavy job on a flat
  laptop, and the owner sees who asked and what they were told.

What this must not do: add a daily step, a new screen the owner must open, or a way for an agent to
learn more about the owner's devices than the owner agreed to.

## Findings: what was planned, what merged, what is missing

### What was planned

| Brief | What it said about device state |
|-------|---------------------------------|
| Round one (2026-12-19), FRONT-1 `device_state` | A phone reports its own battery, charger, thermal, memory, network and disk to HQ. Folded into A4 on 2026-12-20. |
| Walk-away, hosts, tiny models (2026-12-20), workstream A4 | A machine registry, and `host.facts` for every computer. The phone fills the same shape. |
| A5 `host.clean` and B3 placement | Read the registry's facts: a machine under 15 GB free gets a clean look, a work start picks the machine that can carry it. |
| Hub follow and failover (2026-12-20), slice 5 | The phone reports battery and charger so the other phone can decide whether to take over. |
| Multi-agent readiness (2026-12-21) | One actor id per call (ID1 and ID2, merged), so a read can be audited by who made it. Nothing about device state. |

### What merged

- A4 (PR 1487): `host.facts` on every host (disk per volume, battery and charger, heat, memory,
  network kind, uptime, installed agent programs, top programs by name), the `machines` table
  (migration 237), polling every 10 minutes and every 2 minutes while a target is missed, and the
  `machines` field of `host_overview` and `hq machines`. Fixed argv, no shell, no card.
- `hq_tools::machines::record_device_facts`: the writer a phone is meant to call. Tested.
- Slice 5 of hub failover (PRs 1507, 1508): the app's `PowerWatcher` writes the phone's battery,
  charger and a goodbye to `hqhome/device-power.json`, and the bridge offers it to the follower
  phone as `hub-state`.
- A5, B3 (placement), and the low-disk Needs-you item read the facts for computers.

### What is missing, and why the phone's own state is blank

1. **Nothing calls `record_device_facts`.** It has no caller outside its tests. The phone side was
   skipped on purpose in A4 because the Android app is compiled in CI only
   (`docs/techdebt/machine-facts-phone-side-not-built.md`), and the transport for a second phone was
   left as an open choice.
2. **The phone's battery has one reader, and it is not the registry.** `device-power.json` feeds
   `hub-state` for the other phone and the failover decision. It never reaches `machines`,
   `host_overview` or any chat tool. It also holds only battery, charger and goodbye.
3. **`native` on a phone hub is a pointer to a process that does not exist.** `native` means the
   built-in host (`hq host serve`, its socket and its operator token). The hub on an Android phone
   does not run it, so every call to `native` fails with the missing operator token. Nothing treats
   a phone hub as its own machine. This is the exact error the owner saw.
4. **The night read guesses.** `night.rs::read_power` reads `/sys/class/power_supply`, which Android
   may refuse an app (`docs/techdebt/night-read-phone-power-unverified.md`). It was never checked on
   the A32.
5. **The laptop's `facts: null` is an old build, not a fault.** It runs `0.9.1-main.1385`, which
   predates `host.facts`; the Air (1439) and the Note 10 Linux box (1429) answered with facts. A host
   too old to know the question is recorded as `SeenOnly`, and nothing says "update this host to see
   its facts".
6. **No chat tool reads facts.** `host_overview` is the only reader, it is a large one-shot snapshot
   of everything, its description is capped at 1,300 bytes, and a refresh asks every host, lane
   quota and desktop app at once. There is no "battery of the A32" call, no freshness argument, and
   no per-machine ask.
7. **No sprint gave HQ an interactive view of its own device.** The phone has write-side tools
   (`phone_adb` from the Mac, the control rungs and modes, device actions for calendar and
   contacts), but no read of its own state. T5 screen time (`UsageStats`) reads app usage, not
   power, storage or heat.
8. **Other agents cannot ask.** The MCP profiles (`read`, `notes`, `full`) are exact lists and none
   holds a machine read. There is no scoped permission for an outside agent to see a device.

## Design

### One tool for the numbers: `device_state`

Read-only, no card in the owner's own chat. It returns typed numbers and fixed words, never free
text from the machine, so it does not taint a session.

```
device_state { host?: string, groups?: [string], fresh?: boolean }
```

- `host`: a machine as `host_overview` names it. Omitted means "this device" (the hub's own
  machine). `host: "all"` returns one line per machine (battery, charger, free disk, how old).
- `groups`: any of `power`, `storage`, `memory`, `load`, `thermal`, `network`, `uptime`, `tools`.
  Omitted means a short summary: power, storage, memory, network.
- `fresh`: measure now instead of reading the store. Bounded to 8 seconds per machine (the same
  bound `machines::refresh` uses). The result is written back to the store, so a direct check by the
  owner or by an agent updates what every later question sees. There is no rate limit (decision D4);
  a `fresh` ask that arrives within 30 seconds of the last measurement of that machine is answered
  with that measurement and says so, so a burst of asks does not cost the phone battery.

Every group comes back with its own freshness, never a bare number:

```json
{ "host": "a32", "kind": "phone", "status": "ok",
  "power": { "battery_percent": 52, "on_charger": false, "health": "good",
             "temp_c": 31.2, "saver": false,
             "as_of": 1766332800, "age_s": 41, "source": "measured_now" },
  "storage": { "free_gb": 18.4, "total_gb": 54.0, "as_of": 1766332800, "age_s": 41, "source": "measured_now" },
  "memory": { "free_percent": 21.0, "low": false, "as_of": 1766332800, "age_s": 41, "source": "measured_now" },
  "network": { "kind": "cellular", "metered": true, "validated": true, "as_of": 1766332800, "age_s": 41, "source": "measured_now" } }
```

- `source`: `measured_now`, `cached` (read from the registry), `reported` (a device told us, we did
  not measure).
- A field the machine cannot give is **absent with a reason**, never zero or a guess:
  `"battery_percent": null, "battery_percent_why": "not_reported"`. The reasons are a closed list:
  `not_reported`, `needs_permission`, `not_on_this_android`, `no_battery`, `host_too_old`.
- `status` per machine: `ok`, `stale` (older than 30 minutes, shown with its age), `offline` (did
  not answer its last look; last facts kept and labelled), `unsupported` (host build too old, with
  the build it runs and the one that added facts, and "update it with `host_update`"),
  `not_reported` (a device that has never reported), `denied` (the caller has no grant).

### What an offline machine returns

The last facts HQ has, marked `"status": "offline"`, `"stale": true`, `"as_of"` and `"age_s"`,
`"last_seen"`, and one plain reason in a closed list: `connection_refused`, `key_not_allowed`,
`timed_out`, `host_off`, `no_route`. A reading from an offline machine is never presented as its
state now. A machine silent for a week stays in the registry (existing rule) and the overview
suggests `hq machines forget` for an entry that has never answered (a renamed computer that still sits in the list).

### A second tool for names: `device_apps` (decision D3: included)

Program and app names are free text: an app can be named anything. Names are bounded and cleaned
(existing `sanitize`), and the tool carries `UntrustedSource`, so a session that read it is
tainted. It is a separate tool so the numbers tool stays clean.

```
device_apps { host?: string, kind?: "recent" | "installed" | "running" }
```

What each machine can honestly answer, and what the result says it is:

- **Mac and Linux**: `running` is the busiest programs by name only (already in `host.facts`),
  never a command line, a path or a window title. `installed` is not offered.
- **Android phone, no root**: the OS gives an app no list of other running apps, so `running` is
  refused with the reason `not_possible_on_android`. Two things it can give:
  - `recent`: apps used lately, top N by foreground time over the last day, from `UsageStats`
    (already granted for T5 screen time).
  - `installed`: the apps on the phone. Android 11 and later hides other apps from an app unless it
    declares `QUERY_ALL_PACKAGES`. The HQ app is installed by its own updater, not from a store that
    forbids that permission, so it can declare it. This is a privacy-relevant permission, so it is
    added only in the slice that builds `installed`, and the owner sees it at update time.
  Both go through the existing `ScreenContextRules.denied` list, so a banking app or a messenger
  never appears, and neither says whether an app is open now.
- The result always carries `kind` as asked and `source`, so "recently used" is never read as
  "open now".

Who may ask: the owner's own chat with no card (the result taints the session), an outside agent
only through a card each time (no standing grant covers it). For a phone other than the hub, the
list is pulled over the bridge on request, not stored: app lists are not kept in the status store.

### Where each machine's numbers come from

| Machine | Source | Notes |
|---------|--------|-------|
| A Mac or Linux computer | `host.facts` over the gate, existing | Add battery health and cycle count (`ioreg -rn AppleSmartBattery`, fixed argv), time to empty (`pmset -g batt`), swap. Parsers over sample text. |
| The hub's own phone | Hub measures what it can, the app supplies the rest, merged | Below. |
| Another phone | The phone offers a `device-facts` bridge service to the hub; the hub pulls | Below, decision D1. |
| Anything that cannot be asked | `record_device_facts` (exists) | Same shape, bounded, device clock not trusted. |

### The phone's own device (first)

The hub process and the app share one Android app uid, which decides what each can read. The hub
(a native binary) can call `statvfs` for storage, read `/proc/meminfo` (available memory),
`/proc/loadavg` and `/proc/uptime`, and read the default route. It **cannot** reliably read battery,
thermal status, power saver or network capabilities, because Android hides those behind Java APIs
and sysfs power files are often denied to apps. So the work splits:

1. **The app writes `hqhome/device-facts.json`** (full `MachineFacts` shape, schema 1, under 4 KB,
   written beside and renamed in, the way `PowerWatcher` already writes `device-power.json`).
   Fields and sources, no root, no new dangerous permission:

   | Field | Android source | Needs |
   |-------|----------------|-------|
   | `battery_percent`, `on_charger`, charge type | `ACTION_BATTERY_CHANGED` sticky intent (`EXTRA_LEVEL`, `EXTRA_SCALE`, `EXTRA_PLUGGED`) | nothing |
   | `health` (good, overheat, cold, dead, over_voltage, unknown) | `EXTRA_HEALTH` | nothing |
   | battery temperature | `EXTRA_TEMPERATURE` (tenths of a degree) | nothing |
   | capacity health and cycle count | `BATTERY_PROPERTY_*` and `EXTRA_CYCLE_COUNT`, newer Android only | nothing; absent with `not_on_this_android` where missing |
   | `saver` | `PowerManager.isPowerSaveMode` | nothing |
   | `throttled` | `PowerManager.currentThermalStatus` (API 29) | nothing |
   | network kind, metered, validated | `ConnectivityManager` and `NetworkCapabilities` (`NOT_METERED`, `VALIDATED`) | `ACCESS_NETWORK_STATE`, already held |
   | memory low and available | `ActivityManager.MemoryInfo` | nothing |
   | storage (data partition, shared storage) | `StatFs` | nothing |
   | `tools` | HQ's own app versions only (`PackageManager` for the named HQ packages) | nothing; no general package list (Android 11 hides it) |

   Whether the A32's Android version gives capacity health and cycle count is unknown here. The
   plan asks for them and accepts their absence with a stated reason. To check on the phone.

   Never collected: location, Wi-Fi name or address, IP and MAC addresses, serial or IMEI, contacts,
   notifications. The installed and recent app lists are a separate tool (`device_apps`), never part
   of this file.

2. **The app keeps it fresh without being asked.** It registers for battery, connectivity and
   power-saver changes, rewrites the file when one changes (at most once per 30 seconds)
   and every 5 minutes while the hub runs. `PowerWatcher` moves into this writer and keeps writing
   `device-power.json` unchanged for `hub-state`, so failover is not touched. The receiver runs
   whenever the hub does, not only while the bridge does (today's limitation).
3. **The hub reads the file at each ask** (like `own_state`), adds the fields it can measure
   itself, and records the merge as the machine row of the hub's own device. A part older than 15
   minutes (`FRESH_MS`) is shown as `not_reported` with its age, never as the last value. Each part
   carries its own `as_of`, so a fresh disk number and a 12 minute old battery number are not
   presented as one reading.
4. **`native` on a phone hub resolves to this device.** On Android the `native` host name no longer
   goes to the gate. `host_overview` shows it as the hub's own machine with its facts (or
   `not_reported`), never as "operator token: No such file". This is the one change to the existing
   host layer.
5. **`fresh: true` asks the app to measure now** through the existing channel the app and the hub
   share (a small request file the app watches, answered by rewriting `device-facts.json`), bounded
   to 3 seconds, falling back to the cached file with its age. No chat turn is needed, so an
   outside agent's call works while the screen is off.

The night read (`night.rs`) switches to this file, which ends the unchecked sysfs guess.

### Other phones (the Note 10+, a second A32), decision D1: pull over the bridge

A peer phone has no door to post to (`machine-facts-phone-side-not-built.md`), so the hub pulls.
Every phone offers a `device-facts` service to the peers named in a short list (the hub), exactly
the way `hub-state` is offered to `bridge.followers`. The hub pulls on the same rhythm as a computer
and writes what it gets into the same store. Pull matches how computers work, uses the peer access
list that already exists, and needs no new HTTP route or owner-authenticated door. A phone that is
off or unreachable is recorded `Silent`, and the last facts stay with their age.

"What is the Note 10+'s battery?" is then `device_state { host: "<its name>" }`, from any phone,
computer or approved agent that can reach the hub. If the Note is the one asked and the hub is the
A32, the answer is the A32's last pull of the Note, with its age, or a fresh pull on `fresh`.

### One place for every machine's status, kept current by a daemon task (decision D4)

There already is one place: the `machines` table (migration 237), read by `host_overview`,
`hq machines` and, after S1, `device_state`. The daemon already fills it for computers on the
host-builds tick, every 10 minutes and every 2 minutes while a target is missed. This plan makes
that task cover every machine:

- One daemon task, `machine_status`, replaces the call inside the host-builds tick. It asks each
  computer's host (`host.facts`), pulls each other phone over the bridge, and reads the hub's own
  device (S2), then writes all of it with `machines::record`.
- Rhythm: 10 minutes, 2 minutes while a target is missed, skipped for a machine whose last reading
  is under 2 minutes old (a direct check just happened). A machine that did not answer is asked
  again at the normal rhythm, not in a loop, and its last facts stay labelled offline.
- Every write path ends in the same `record`: the daemon, a `fresh` read by the owner, a `fresh`
  read by an approved agent, `hq machines look`. A direct check therefore updates the store for
  everyone, and the store records who caused the last measurement (`measured_by`: `daemon`,
  `owner`, or an actor id).
- It holds the latest reading per machine, not a history. A short history for battery trends is not
  in this plan; it is a small addition later if the owner wants "how fast does the Note drain".

### Who may ask, and what the owner sees

Three kinds of caller, one rule each:

| Caller | Groups | Card |
|--------|--------|------|
| The owner's own chat and the owner's paired devices | All numbers groups, any machine | None |
| A helper HQ launched (`helper:<session>`) | `power`, `storage`, `memory`, `load` of the machine it runs on | None (`OwnToolNoAsk`, session token already limits it to its team) |
| An outside agent on its own key or a claude.ai connection (`pr_<name>`, `grant:<id>`, `env:<scope>`) | Nothing until the owner agrees | An owner card, once, by scope |

For an outside agent:

1. `device_state` is on no profile today, so the agent's first call answers like a tool that does
   not exist. Add it to `read` as a **request-only** tool: the call is accepted, finds no grant,
   raises one owner card and answers `{"status":"denied","needs":"owner","request":"..."}`.
   (Card wording: "Codex on the laptop wants to read the battery, storage and network of: A32, MacBook
   Pro. Allow for 1 hour, until tonight, or not now".)
2. The owner's answer creates a **machine read grant**: actor id, machines (a list or all), tier
   (`basic` is power, storage, memory, network; `detail` adds load, thermal, uptime, tools), and an
   end time. The longest end time offered is 24 hours; nothing is permanent. An earned rule is not
   offered (this is not a streak candidate, a card every day is cheap and the reads are not a
   convenience the owner wants hidden).
3. Every read, allowed or refused, writes one audit row: actor id (from ID1), machine, groups,
   `fresh` or not, outcome, time. `hq machines audit` lists them and the morning brief mentions an
   outside agent that read a device. The rows are device-local and never leave the hub.
4. **Stop everything** revokes every machine read grant, with the other grants.
5. A grant never covers `device_apps`. An app list is asked about on a card each time.

Tool traits (`crates/hq-tool-api/src/traits/table.rs`): `device_state` is `KeyRead` (so a read key
reaches it for the request only), `OwnToolNoAsk`, `KeySession`, and the owner chat reads it with no
card; it is not `UntrustedSource`, because it returns numbers and a closed list of words.
`device_apps` is `UntrustedSource` and `ConnectorConfirm` (a card every time for a connector), and
is on no scoped profile: an outside agent reaches it only through the card.

### Taint and privacy limits

- `device_state` returns no string a machine chose, only numbers, booleans, and words from fixed
  lists (health, network kind, platform, tool names from HQ's own program list). A hostile machine
  cannot put text in front of the model through it.
- Process and app names are the only free text, and only `device_apps` carries them: bounded,
  control characters stripped, `UntrustedSource`. App lists are not stored in the status store.
- Device state is not sent to a push service, a relay or a third party (`ADOPTION_DATA.md` rule):
  chips and the Now strip read it on the device. It reaches a model only when the owner or an
  approved agent asks, in that turn's tool result, like any other tool result. A model provider
  sees a battery percentage the same way it sees any chat; the owner's English-only, minimal
  third-party processing direction is kept by sending groups only on request and summaries by
  default.
- A `fresh` read is not a nudge, so it does not touch the nudge budget. It has no rate limit, and
  only a 30 second coalescing window, because it costs phone battery.
- No write is added. Interacting with a device stays in the tools that exist (`phone_adb`, the
  control rungs and modes, `host_run` looks, `host_clean`, `host_update`), each with its own card.
  The only new thing "interactive" is that `fresh` makes the device measure itself.

### Fixing what the owner saw, without waiting for the tool

Slice 0 changes only wording and plumbing in `host_overview`:

- `native` on a phone hub shows as this device and says what it can report.
- A host that answered without facts says which build it runs, which build added facts, and
  "update with `host_update`".
- An offline host gives one plain reason from the closed list above, not the raw transport error.
- A machine that never answered and is not configured any more gets a "forget it?" line.

## Slices

Every slice: unit tests, `cargo clippy`, `cargo nextest run -p <crate>`, a note in the vault, and a
techdebt file for anything left unseen on a device. Android parts are compiled in CI only and say so.

| # | Slice | Tests | Needs on a device |
|---|-------|-------|-------------------|
| S0 | Honest rows in `host_overview`: phone hub `native` is this device, host-too-old hint, closed offline reasons, forget hint. No new tool. | Scripted hosts in `host_overview/tests.rs`; status and reason tests in `machines/tests.rs`; a phone hub makes no gate call. | None |
| S1 | `device_state` tool over the store: `host`, `groups`, `fresh` (written back to the store, 30 second coalescing), `all`, per-group freshness, offline and stale statuses, closed reasons. Trait row, `layers.toml` entry, catalogue budget (loaded by `tool_search`, not eager on the phone). | Tool tests for cached, stale, `SeenOnly`, offline, unknown host, `fresh` with a scripted host and write-back, coalescing, groups filter, no free text in output (property test over hostile facts). Phone prompt budget test unchanged. | None |
| S2 | The phone's own device: `DeviceFactsWriter` in the app (pure functions in Kotlin with JVM tests, like `PowerWatcherTest`), hub reads `device-facts.json`, adds `statvfs`, `/proc/meminfo`, `/proc/loadavg`, merges per-part freshness, records via `record_device_facts`, `native` on a phone hub resolves to it, `night.rs` reads it, the measure-now request file. | Rust: parse and bound the file, stale part becomes `not_reported`, merge, a file with newer schema refused, a missing file gives `not_reported`. Kotlin: percent, health mapping, saver, network caps mapping, write rate limit. | A32: battery, charger, health, temperature, thermal, storage, memory, network match what Settings shows; `fresh` works with screen off; checklist in `docs/techdebt`. |
| S3 | Other phones and the daemon task: `device-facts` bridge service offered to named peers, the hub pulls; the `machine_status` daemon task covers computers, phones and the hub's own device; `measured_by` on every write. | Loopback endpoint tests as in `hq-bridge/src/state.rs`: offered only to named peers, size cap, old reading is not trusted, silent peer keeps last facts with age. Daemon task: rhythm, skip when fresh, breach speeds it up, one slow machine does not hold the others. | Note 10+ and A32 paired. |
| S5 | Outside agents: request-only `device_state` on `read`, machine read grants (new table, next free migration number after fetching main), owner card, audit rows, `hq machines audit`, Stop everything revokes. | Mirror `scope_profiles.rs`: each profile before and after; a grant of `basic` refuses `detail`; expiry; revoke; audit row per call with the actor id; a tainted caller cannot approve its own request; card text is built only from cleaned names. | A real second agent (Codex or Gemini key) and a card tap on the phone. |
| S6 | `device_apps`: `recent` and `installed` on Android, `running` on computers, the deny list, `UntrustedSource`, a card every time for an outside agent, app side (`UsageStats` read, `QUERY_ALL_PACKAGES`), pulled over the bridge for another phone. | Name cleaning, deny list, taint set, `running` refused on Android with its reason, no app list lands in the store. Kotlin: aggregation and deny list. | A32 and Note 10+: lists match Settings, a denied app never appears. |
| S4 | Richer computer facts: battery health and cycles, time to empty, swap. Version bump to schema 2 with older readers ignoring new fields. | Parsers over sample `ioreg` and `pmset` text; a schema 2 report read by a schema 1 reader keeps its fields. | A real Mac run (unit tested only until then). |

**S3 as built (2026-12-21).** There is no new daemon task: the existing host-builds tick already
polls every computer (10 minutes, 2 while a target is missed) and, on a phone hub, joins the phone's
own report (`machines::own_device`). The new half is in the bridge process (`bridge_facts.rs`): every
10 minutes, and at once when a chat asks (a request file beside the config, like the app's), it asks
every paired device for its `device-facts` report and records it in the same machine list as
`phone-<name>` with `measured_by: bridge`. A device offers the service only to the devices in
`bridge.facts_peers`, which the owner sets with `facts_allow` ("Let it see how this phone is" on the
paired-device row). A silent device keeps its last facts, read as old. `device_state` finds a machine
by a spoken name ("note 10") when exactly one fits, and says which when two do. Every record says who
measured it: `self`, `host` or `bridge`.

**S5 as built (2026-12-21).** The owner's own chat, a paired device and the full key read with no
card. Every other caller (an agent's own key, a claude.ai connection, a scoped key, a helper) is
refused until the owner approves a card. The first ask files one card ("Let pr_codex see how Laptop
is?") and answers `denied` with `request: filed`; later asks answer `waiting`; a dismissed card
answers `declined` and is not filed again. The card tool only knows approve and dismiss, so the plan's
choice of "1 hour, until tonight, or not now" became one fixed length: an approval is spent into a
grant that lasts one hour (`hq_db::machine_grants`, cap 24 h in the table). A card names one machine
(or every machine) and one tier: `basic` is power, storage, memory and network; asking for load,
heat, uptime or tools needs its own `detail` card. Three cards per caller may wait at once. The card
text is built from the cleaned actor id and the registry's own machine names, never from text the
caller sent, and an unknown machine answers with no list of the known ones. Every ask, allowed or
not, writes an audit row with the actor id (`hq machines audit`). Stop everything ends every grant
and voids an approval nobody has used. A tool that raises a card is not `ReadOnly`, so it is not on
the read key. **Reach as built (2026-12-22):** `device_state` and `device_apps` carry `KeyAgent` in the
traits table, so an outside agent with its own `hqp_` key can call them and gets a card for each
machine (`device_apps`: a card each ask). They are not on `KeyRead`, so a read-only key or a
connector's read grant never reaches them. A test holds both facts.

**S6 first half as built (2026-12-21).** `device_apps { host?, kind? }`. A computer answers
`running`: the busiest programs by name from its last facts. This phone answers `recent` (apps used
in the last day, most time first, with minutes) and `installed` (apps with a launcher icon). A phone
refuses `running` with `not_possible_on_android`. Two changes from the plan: `installed` does **not**
need `QUERY_ALL_PACKAGES`, because the manifest already lets the app see launcher apps (the Screen
time list uses the same), so no new permission is added; and `recent` needs the same two switches as
Screen time (the owner's small switches and Usage access), and says which one is missing. The hub
asks over a request file and the app answers in a reply file, which the hub reads once and deletes:
an app list is in no table and no cache. The app drops banks, wallets, money apps, password
managers and HQ itself (`ScreenContextRules.denied`) before it writes, and the hub cleans every name
again. The owner's own chat reads it with no card; any other caller needs a card for each ask, and
a grant for `device_state` does not stand in for it (`access::authorize_apps`).

**S6 second half as built (2026-12-22).** Another phone's apps are asked over the bridge, on a
request only: the `device_apps` tool leaves a request file, the bridge process asks the paired phone
for service `device-apps` (one line, `recent` or `installed`) and leaves a reply file, which the tool
reads once and deletes. The phone being asked must list the asker in `bridge.apps_peers`, a list apart
from `facts_peers`: seeing how a phone is does not let a device see its apps ("Let it see which apps
are on this phone" on the paired-device row). That phone's own app answers, after its deny list, and
the asker cleans every name again. Nothing is stored on either side. An unlisted asker is told the
phone has not agreed, with where to switch it on.

**S4 as built (2026-12-22).** A Mac or Linux machine tells more of its battery and memory:
`power.capacity_percent` (what the battery still holds against new), `power.cycles`,
`power.minutes_to_empty` (only while on the battery) and `memory.swap_used_percent`. A Mac reads them
from `ioreg -rn AppleSmartBattery`, `pmset -g batt` and `sysctl vm.swapusage`; Linux from the battery
folder under `/sys/class/power_supply` and `/proc/meminfo`. Each is left out when the machine does
not give it. `SCHEMA` stays 1 on purpose: the fields are optional, so an older reader keeps what it
knows, and a bump would make an older hub refuse a newer host's whole report (the `schema <= SCHEMA`
check). The hub bounds them on the way in and `device_state` shows them in the `power` and `memory`
groups. A target (battery under 20%, heat) is judged on the same fields as before.

Order (changed 2026-12-21 after the owner's answers): S0, S1, S2 deliver "what is the A32's
battery?". S3 follows at once because the owner wants to ask about the Note 10+ and wants one
always-current store. S5 and S6 are now in scope (outside agents by card, app lists) and come before
S4, which is the least needed and moves last.

## Decisions (owner, 2026-12-21)

- **D1, other phones: pull over the bridge.** Yes. The owner can ask about the Note 10+ from any
  phone, computer or approved agent.
- **D2, outside agents: through an owner request card.** Yes, S5 is in scope. No standing read, a
  card creates a scoped, time-limited grant.
- **D3, `device_apps`: included.** The phone can list recently used and installed apps and the
  computer its running programs, each said plainly for what it is (S6).
- **D4, replaced:** no `fresh` rate limit. Instead a daemon task checks every machine on a rhythm
  and stores the result in one queryable place, and a direct check by the owner or an agent writes
  to the same store.

## Push back

- Android cannot tell an app which other apps are open right now. `device_apps` says "recent" and
  "installed", never "running", on a phone. That is a platform limit, not a gap to chase.
- `installed` needs `QUERY_ALL_PACKAGES` on the phone, a broad permission. It lands in S6 only, with
  the deny list, and the app list is never stored or sent anywhere but the asking tool result.
- Capacity health and cycle count on the A32 may simply not exist. The plan treats that as an answer,
  not a bug to chase.
- S5 and S6 are the part most likely to go unused. They are built after S0 to S3 so the first
  four slices stand alone if the owner changes his mind.

## Not in this plan

Pushing a reading when a threshold is crossed (a phone can push on change once S2 exists, but the
owner has not asked for alerts), a Settings card for device state, anything that changes a setting on
a device, root access, a battery history, and per-machine target specs.
