# The `hq` binary and its commands

Notes for working under `crates/hq-cli/`, moved out of the root `CLAUDE.md` so an assistant loads them only when it is in this area. The root file has the rules that apply everywhere.

## Entry points

| What | Path |
|------|------|
| CLI binary | `crates/hq-cli/src/main.rs` |
| The notes check (`hq vault health [--json] [--apply [--tier a|all]]`, `hq vault repairs`, `hq vault repair --undo <run>`, the Notes line in `hq doctor`, daemon task `vault-health` every 6 hours, off with `daemon.vault_health: false`) | `crates/hq-cli/src/commands/vault_health.rs`, `crates/hq-cli/src/commands/start/daemon/tasks_slow/vault_health.rs`, `hq_tools::vault_health`, `GET /api/vault/health` in `crates/hq-web/src/vault_health_api.rs`, `apps/hq-web/src/routes/notes/health.tsx`, `docs/VAULT_HEALTH.md` |
| Pull-based updates | `crates/hq-update/`, `crates/hq-cli/src/commands/update.rs`, `deploy/install.sh`, `deploy/update/`, `docs/UPDATE_SYSTEM.md` |
| Encrypted backup and restore (`hq backup create|verify|restore|keygen|prune|pull`, `hq restore`, the opt-in `backup:` daemon task) | `crates/hq-backup/` (`archive.rs` create, verify and restore with every check, `crypto.rs` the sealed container, `key.rs` passphrase and key file, `snapshot.rs` the consistent database copy, `retention.rs`), `crates/hq-cli/src/commands/backup.rs`, `crates/hq-cli/src/commands/backup_pull.rs` (copy the hub's newest backup to this machine; the route is `crates/hq-web/src/backup_download.rs`), `crates/hq-cli/src/commands/backup_circle.rs` (`pull --circle`: the newest copy into the owner's Kibiina circle), `crates/hq-cli/src/commands/start/daemon/tasks_periodic/backup.rs`, `BackupConfig` in `crates/hq-core/src/config/backup.rs`, `hq_db::migrations::newer_migrations`, `docs/BACKUP.md` |
| Restart notices | `crates/hq-cli/src/commands/notify_restart.rs` (`hq notify-restart`) |
| Daemon scheduler | `crates/hq-cli/src/commands/start/daemon/mod.rs` |
| `hq web` (host the web UI: foreground, `--detach`, `status`, `stop`, `--json`) | `crates/hq-cli/src/commands/web.rs`; shared server setup `build_web_state` and `default_static_dir` in `crates/hq-cli/src/commands/start/mod.rs`. Agents setting HQ up for someone should run `hq web --json` (it detaches) and read `login_url`. |
| `hq phone` (the web app on the owner's phone from any network: `status [--json]`, `on`, `code`, `off`). Agents helping someone set it up follow `status --json` and `docs/PHONE_WEB_APP.md` | `crates/hq-cli/src/commands/phone.rs`, `docs/PHONE_WEB_APP.md` |
| The Scorecard (`hq scorecard [--print]`, daemon task `scorecard` once a day, off with `daemon.scorecard: false`): `HQ/Scorecard.md`, counts only, each measure with the change since its last run (the runs ride in a JSON comment at the end of the note, no table), "not measured" where there is no source | `crates/hq-tools/src/scorecard/` (`sources.rs` one function per measure, `mod.rs` render and history), `crates/hq-cli/src/commands/scorecard.rs`, `tasks_periodic/scorecard.rs`. It reads tool and skill use, so it is adoption data: `crates/hq-tools/tests/adoption_stays_local.rs` guards it. A new measure is one function in `sources.rs` and a test; give it a source or say "not measured". |
| The engine worker (`hq e2e-worker`, hidden, started by a lane runner, never typed): the Ekyuma agent browser engine as a subcommand, pinned by git tag in `Cargo.toml` (`deny.toml` allows only that repository). `main` runs it before any env file, config, tracing or runtime, so it gets none of HQ's state and stdout carries only protocol lines. Raising the tag = run `scripts/sync-ekyuma-transcripts.sh` (copies the engine's recorded transcripts into `tests/e2e_protocol/`, `--check` verifies) and the replay test `tests/e2e_worker.rs` must pass. Unix, not Android | `crates/hq-cli/src/commands/e2e_worker.rs`, `crates/hq-cli/tests/e2e_worker.rs`, `docs/plans/agent-engine-pure-rust.md` |
| Chrome Native Messaging bridge (`hq chrome install` writes the host manifest `online.agenthq.browser.json` and unpacks the extension to `~/.hq/chrome-extension/`; `hq chrome-bridge` is the stdio host Chrome spawns, `hq chrome-bridge serve` the probe server; `hq host serve` owns the socket `~/.hq/chrome-bridge.sock` and answers `browser.*`; the `browser` tool is `crates/hq-tools/src/browser.rs`; Unix only). `main` runs it before any env file, config or tracing, because stdout carries only framed protocol messages | `crates/hq-cli/src/commands/chrome_bridge.rs`, `crates/hq-cli/src/commands/chrome.rs`, `crates/hq-host/src/chrome_bridge.rs`, `chrome_install.rs`, `browser.rs` (saved logins: `browser/fill.rs`, `browser_logins.rs`, `docs/plans/browser-credentials.md`), `packages/chrome-extension/`; the whole chain on a real Chromium: `crates/hq-cli/tests/browser_live.rs` |
| The vault score (`hq vault score`, weekly daemon task `vault-score`, off with `daemon.vault_score: false`): the owner's question sheet under `Exports/Vault-Score/` run through `vault_search`, `find` and `context_packet`; the result holds places and totals only, never question text or note names | `commands/vault_score/` (`sheet.rs` the sheet and placing), `tasks_periodic/vault_score.rs`, `docs/VAULT_SCORE.md` |
| LLM usage report | `crates/hq-cli/src/commands/usage.rs` (`hq usage`/`cost`/`summary` read hq-db `task_outcomes`) |

## Rules

- **Disk watchdog**: `crates/hq-cli/src/commands/start/daemon/tasks_periodic/disk_watchdog.rs` is a 6-hour daemon task
  that checks overall disk usage, the bun install cache, and `node_modules` and
  `target` bloat under configurable roots, putting a report in the owner's inbox on
  breach. Config: `disk_watchdog:` in `~/.hq/config.yaml`.
- **Disk reserve**: a 32 MB file `_data/vault.db-reserve` that is freed when storage runs low or a
  write meets a full disk, so the database keeps writing. Mechanics and thresholds:
  `crates/hq-core/src/disk_reserve.rs`; release on a low reading or a refused write:
  `crates/hq-db/src/disk_guard.rs` (called from `Database::with_conn`, never makes the file); make,
  put back and the one notice a day: the 30-second daemon task `disk-reserve`
  (`tasks_periodic/disk_reserve.rs`, runs on every edition). Config: `disk_reserve:`. The name starts
  with `vault.db` so backups skip it; the watchdog counts it as free space.
- **Backup gap**: `hq_backup::health::assess` decides (none set up, none yet, stale after 2 days) and
  three readers show it: the Backup section of `hq doctor` (`commands/doctor.rs`), the weekly daemon
  task `backup-digest` (`tasks_periodic/backup_digest.rs`, device-only source, `daemon.backup_digest`)
  and the `now_backup` suggestion in `hq-web/src/now_api.rs`. Read only; enabling stays the owner's.
- **Tool failure digest**: `crates/hq-cli/src/commands/start/daemon/tasks_periodic/tool_failure_digest.rs`
  is a weekly daemon task that groups the week's failed tool calls (`tool_usage`) by a
  normalized error signature (`hq_db::tool_failures`), compares them with the week before
  and puts one item in the owner's inbox. No model is involved. Off with `daemon.tool_failure_digest: false`.
  When it fires it also adds a "Finding tools" line from `hq_db::tool_routing` (searches that found
  nothing, tools loaded on demand, wrong tool names): counts only, never the words searched for.
