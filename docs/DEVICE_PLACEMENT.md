---
audience: owner
order: 91
summary: "Ask which of your devices could take a job, why the others cannot and what would clear it, before anything moves."
updated: 2027-01-02
---

# Device capabilities and the placement dry run

Ask where a piece of work could run before you move anything. HQ answers with the computer or
phone that would take it, why each other one would not, and what would have to change. It starts
nothing, sends nothing and writes nothing.

Helper starts are still placed as before (`agent_host.placement`), and goals still pick their own
computer. This is not a second scheduler.

## Commands

```bash
# What every machine HQ knows can take now, as JSON
hq machines inventory

# Where the jobs in a plan file could go
hq machines plan my-plan.json
hq machines plan my-plan.json --json

# Replay the made-up lab sample. It reads the file only
hq machines plan crates/hq-core/src/capability/samples/h1-lab-plan.json
```

A plan that lists its own `devices` and `now` replays offline and gives the same answer every time.
A plan without them is answered from this machine's registry. No machine is asked, so run
`hq machines look` first for fresh readings.

## The advertisement (`hq.capability.v1`)

One per device. A field HQ was not told is absent, and absent is never read as zero or as fine.

| Field | Meaning |
|-------|---------|
| `node_id` | The machine registry's id |
| `site_id` | Where you said it is kept. Informational only |
| `platform`, `arch`, `hq_version` | What it runs |
| `software` | Programs found on it, from a fixed list. No versions yet |
| `peripherals` | `serial`, `android` |
| `free_bytes`, `battery_percent`, `on_charger`, `battery_overheating`, `hot`, `memory_critical` | Headroom |
| `link`, `metered`, `hq_mobile_bytes_today`, `hq_wifi_bytes_today` | The connection, and HQ's own traffic today |
| `running`, `roles` | Helpers HQ has there, and the roles you gave it |
| `answered`, `last_seen`, `advertised_at`, `expires_at` | Times are unix seconds. Readings last 30 minutes |

## The plan (`hq.placement_plan.v1`)

See `crates/hq-core/src/capability/samples/h1-lab-plan.json` for a whole one. An unknown field is
refused, so a misspelt limit cannot be dropped without a word.

- `declared`, by node id, is your word and is never taken from a device: `site_id`, `scopes` (what
  it may work on), `keeps_for` (the only job purposes it takes), `metered`, `daily_cap_bytes` (what
  HQ may move in a day on a link not known to be free) and `used_today_bytes`.
- `presence` says a device is beside a marker between `from` and `until`. One claim lasts 12 hours
  at most. There is no location tracking.
- `jobs` have an `id` and any of `scope`, `purpose`, `only_nodes`, `beside`, `peripherals`,
  `platforms`, `programs`, `min_free_bytes`, `bytes`, `already_on`, `seconds`, `deadline`.

## How it decides

Jobs are taken earliest deadline first, then as written. A device must pass every one of these, and
the report lists each one it fails:

1. **Permission.** Named by `only_nodes` if set, granted the `scope`, not kept for other purposes,
   and a helper host if the job runs a program and the device has roles.
2. **Locality.** A live presence claim for `beside`.
3. **Hardware and runtime.** The peripherals, platform and programs asked for.
4. **Freshness.** It answered its last look and its readings have not expired.
5. **Resources.** Not low on battery off a charger or overheating, memory not critical, not hot for
   a job that runs a program, and enough disk.
6. **Transfer.** The bytes fit what is left of the daily cap. With no cap, more than 1 MB waits
   unless the link is known to be free.

Those left are ranked by meeting the deadline, then fewest bytes to move, then power (mains,
charging, unknown, battery), then the queue. Bytes, disk and queue time are reserved job by job.

## Known limits

- Reservations last only for the one run. Durable claims are work for the task system.
- The time to move bytes is not counted against a deadline, because no link speed is measured.
- A computer reports `metered` only for mobile data, so say `metered: false` for a free Wi-Fi or
  cable, or large jobs wait there.
- HQ counts its own traffic on a phone only. On a computer, give `used_today_bytes` or large sends
  under a cap wait.
- Program versions are not collected, and a renamed machine gets a new id.
- The helper placement treats an unknown reading as no reason to pass a computer over. This dry run
  does not accept unknown disk, hardware or programs as proof.
