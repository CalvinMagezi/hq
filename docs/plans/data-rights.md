# WS11 plan: data rights for the books (export, delete one subject, delete everything)

> Planning note written against `main` at `9bfef8ef`. Check every path and line before relying on it; nothing here is built unless the code says so.

## Where things are

| Name | Path |
|---|---|
| R | `<repo>` (main at `9bfef8ef`, read only) |
| B | branch `feat/hq-books` in the worktree `<books-worktree>` (in progress, read only) |

Every `file:line` is relative to R's `crates/` unless it says `B:`, `apps/`, `docs/` or `scripts/`. Lines in B can move while WS5 works, so look the symbol up again before editing.

This workstream depends on B. Every PR below branches from `feat/hq-books` until WS5 merges. Bring each PR up to date by merging `main` in once WS5 lands.

## 1. Goal

A person who keeps their books in HQ can do three things:

1. Take everything out, as plain files and as one spreadsheet.
2. Delete one subject (one customer) from the ledger, the originals, the search index, the database and the logs.
3. Delete everything.

Before each action they see what it reaches and what it does not. The screen says plainly that older backups keep a copy. A one-line notice the owner can send to their customers is provided. A page lists every place a copy can be.

## 2. The shape, in one paragraph

A new library crate, `crates/hq-rights`, holds four things:

- the inventory of places (`PLACES`)
- a read-only `scan`, which counts where a name appears
- `erase_subject` and `erase_everything`
- `export_all`

The CLI and owner-only web routes call it.

Erasure never runs while HQ has the data open. The owner's request is written to `~/.hq/run/erase-request.json`. It holds a customer id or "everything", never a name. HQ then restarts, and `hq start` carries out the request before it opens the database (`hq-cli/src/commands/start/mod.rs:27`). So no live session, relay or log writer can copy the name back.

Erasing a subject means three things:

1. `Books::remove_customer` removes the customer exactly (B:`crates/hq-books/src/store.rs:330`).
2. Every other occurrence of the customer's name, in any case, is replaced with `[removed]`:
   - every TEXT column of every table in `vault.db`, found from the schema at run time rather than from a hand list
   - every text file under the vault, `~/.hq`, and HQ's log folders
   - every file or folder name
3. The derived rows are dropped, the FTS indexes are optimised, the WAL is truncated and the database is `VACUUM`ed. This leaves no bytes behind.

Nothing in this design is reachable from a tool, the MCP gateway, chat, or Lite.

## 3. Done when (each line is a named test)

### PR 1: hq-rights core, delete one subject, places

| Test | File | Proves |
|---|---|---|
| `erasing_a_subject_leaves_no_trace_anywhere` | `crates/hq-rights/tests/no_trace.rs` | **The CI gate.** See section 3.1 below. |
| `the_fixture_holds_the_name_before_erasure` | same | The control. The same byte search finds the name in `vault.db`, the WAL, every seeded file and every seeded log before the erase. Without this, the gate could pass on an empty fixture. |
| `a_table_added_later_is_reached_without_listing_it` | `crates/hq-rights/tests/db_pass.rs` | `CREATE TABLE later_feature(x TEXT, y TEXT)` holding the name is redacted, because the pass reads `sqlite_master` and `pragma_table_info` at run time. |
| `append_only_verdicts_are_redacted_and_stay_append_only` | same | A `task_verdicts` row holding the name is redacted. Afterwards `UPDATE task_verdicts` still aborts with `verdicts are append-only` (trigger at `hq-db/sql/095_task_verification.sql:44`). |
| `fts_tokens_are_gone_after_optimize` | same | `SELECT count(*) FROM chat_fts WHERE chat_fts MATCH 'zyxqv'` returns 0 for `chat_fts`, `fold_fts`, `memories_fts` and `notes_fts`. A raw byte search of the database file also finds nothing. |
| `other_customers_and_notes_are_untouched` | `crates/hq-rights/tests/no_trace.rs` | A second customer, their rows, an unrelated note, and its search hit survive byte for byte. `PRAGMA integrity_check` returns `ok`. |
| `case_and_json_spellings_are_reached` | `crates/hq-rights/tests/text_pass.rs` | `ZYXQV plumtree`, `Zyxqv Plumtree` and the JSON-escaped form inside a `meta` JSON column are all redacted. A different spelling (`Zyxq Plumtree`) is left alone, and the report says only the exact spelling is reached. |
| `a_file_named_after_the_subject_is_renamed` | same | `Notebooks/clients/Zyxqv Plumtree.md` becomes `Notebooks/clients/removed.md`. A clash gets `removed-2.md`. A folder is renamed the same way. Index rows for the old path are removed (`hq-db/src/search/reconcile.rs:270`) and the new path is reconciled (`reconcile.rs:373`). |
| `a_binary_file_holding_the_name_is_reported_not_changed` | same | A non-UTF-8 file containing the name bytes is left as it is. Its count shows up in `ErasureReport::binary_files_with_name`, and the screen lists it under "not reached". |
| `backups_are_left_and_named` | `crates/hq-rights/tests/no_trace.rs` | A file named like a backup (`hq_backup::retention::is_backup_name`, `hq-backup/src/retention.rs:42`), with the name inside, is byte-identical afterwards. `ErasureReport::not_reached` contains `Place::Backups`. |
| `scan_changes_nothing` | `crates/hq-rights/tests/scan.rs` | The sha256 of every file under the fixture, the database included, is the same before and after `scan`. |
| `the_request_file_carries_no_name` | `crates/hq-rights/src/request.rs` (unit) | The serialised `EraseRequest` contains only `c<id>`, a kind, a nonce and a time. |
| `reports_and_errors_carry_no_name` | `crates/hq-rights/src/report.rs` (unit) | `Debug`, `Display` and `serde_json` of `ScanReport`, `ErasureReport` and `rights::Error` never contain the name. They hold counts, `Place` keys and ids only. |
| `a_rerun_after_a_crash_finishes_the_job` | `crates/hq-rights/tests/no_trace.rs` | Run the DB pass, skip the file pass (simulated crash), then run `carry_out_pending` again. The end state equals one clean run. The request file is deleted only after the final scan finds zero text hits. |
| `the_name_is_read_from_the_books_not_the_request` | `crates/hq-rights/tests/no_trace.rs` | A request for an unknown `c<id>` erases nothing and reports `UnknownCustomer`. |
| `manifest_has_no_path_to_a_model_or_the_network` | `crates/hq-rights/tests/boundary.rs` | The same check as `hq-finance/tests/boundary.rs`. It forbids `hq-llm`, `hq-memory`, `hq-agent`, `hq-tools`, `hq-mcp`, `hq-web`, `hq-relay`, `hq-bridge`, `reqwest`, `hyper`, `ureq` and `async-openai`. |
| `no_model_facing_crate_depends_on_hq_rights` | same | `hq-tools`, `hq-tools-*`, `hq-agent`, `hq-mcp`, `hq-relay` and `hq-memory` do not list `hq-rights` in their `Cargo.toml`. The test reads `../*/Cargo.toml`. |
| `cli_erase_refuses_without_a_terminal` | `crates/hq-cli/src/commands/books.rs` (unit) | `confirm(phrase, reader, is_tty=false)` returns `Err`. So does a call with `HQ_SESSION_ID` set (`hq-tools/src/harness_session/origin.rs:31`, set for harness panes at `hq-host/src/env.rs:75`). A wrong phrase also returns `Err`. |
| `every_place_has_words` | `crates/hq-rights/tests/places.rs` | Every `Place` key has `data_place_<key>_title` and `data_place_<key>_reach` in `apps/strings/en.yaml`. Every row of `docs/data-rights/README.md` names a `Place` key. The test reads both files. |

#### 3.1 How the CI gate works (`erasing_a_subject_leaves_no_trace_anywhere`)

**Fixture.** A temp folder holds `vault/`, `hqhome/` and `logs/`. The subject is `Zyxqv Plumtree`. The name is seeded into:

- the books
- a chat thread title and message, so `chat_fts` gets a copy
- a thread fold, plus its embedding
- a memory, so `memories_fts` and `memory_embeddings` get copies
- `consolidations`, `entity_nodes` and `value_items`
- a task, a task comment and a `task_verdicts` row
- `owner_approvals.args`, `tool_usage.error_msg`, `background_turns.prompt`, `subagent_runs.output_full` and `harness_sessions.goal`
- `note_prev.text` and `vault_cache.content`
- a note under `Notebooks/` that is indexed by reconcile, with the name in its path and body
- `_threads/web.jsonl`, `_trash/<day>/x.md`, `_system/MEMORY.md`, `_graph/zyxqv-plumtree.md`, `_data/spill/s/x.txt` and `_data/books/.ledger.md.tmp`
- `logs/hq-agent.log` and `hqhome/logs/web.log`

**Action.** Write a request, then call `carry_out_pending`.

**Check.** Read the bytes of every file under the temp folder, `vault.db`, `-wal` and `-shm` included. Every file and folder name is checked too. None may contain `zyxqv` in any ASCII case.

The only exemption is a backup file. `backups_are_left_and_named` asserts it is untouched and reported.

### PR 2: export

| Test | File | Proves |
|---|---|---|
| `export_writes_every_note_and_the_books` | `crates/hq-rights/tests/export.rs` | The output folder holds `notes/` (the vault without `_data`), `books/ledger.md`, `books/customers.md`, `books/ledger.csv`, `books/customers.csv`, `books/books.xlsx`, `chats.jsonl`, `memories.jsonl` and `README.txt`. |
| `export_has_one_column_per_row_field` | same | It destructures `hq_books::Row { id, source, status, kind, customer, date, amount, against, corrects, unsure }` with no `..` (B:`crates/hq-books/src/model.rs:94`). A new field on `Row` therefore fails to compile until the export is updated. |
| `csv_cells_cannot_become_formulas` | same | Names starting with `=`, `+`, `-`, `@`, a tab or a carriage return are written with a leading `'`. |
| `a_name_starting_with_equals_is_text_in_the_workbook` | same | The workbook from `hq_suite_xlsx::write_xlsx` (`suite/hq-suite-xlsx/src/lib.rs:93`) has `XlsxReport::formulas_as_text == 0`, and the cell is a string. |
| `export_refuses_a_target_inside_the_vault` | same | A target under the vault root is refused, so a copy of the names never lands where tools and the index walk. |
| `export_leaves_out_keys_and_the_database` | same | No file from `_data/` except `_data/books/*.md`, and nothing from `~/.hq/`. The files are written private (`hq-core/src/fs_private.rs:31`). |

### PR 3: delete everything

| Test | File | Proves |
|---|---|---|
| `erasing_everything_empties_the_vault_and_keeps_backups_and_settings` | `crates/hq-rights/tests/everything.rs` | After `carry_out_pending`, these are gone: the vault folder's contents, `hqhome/logs`, `hqhome/run` (except the done report) and `hqhome/search_state.db`. The service log files are truncated to 0 bytes. These remain: `hqhome/config.yaml` and a backup-named file in a backup folder inside the vault. `Database::open` (`hq-db/src/pool.rs:160`) on the emptied vault then gives a fresh migrated database. |
| `everything_refuses_a_vault_that_is_home_or_root` | same | A vault path equal to `/`, `$HOME`, or a parent of `~/.hq` is refused before anything is deleted. |
| `a_symlink_out_of_the_vault_is_removed_not_followed` | same | A symlink in the vault that points outside is unlinked. Its target survives. |

### PR 4: owner-only web routes

| Test | File | Proves |
|---|---|---|
| `data_routes_need_sign_in_even_for_get` | `crates/hq-web/src/data_rights_api.rs` (unit) | With sign-in off, `GET /api/data/customers`, `GET /api/data/export/books.xlsx` and `POST /api/data/erase` answer 403. This differs from `require_sign_in` (`hq-web/src/github_connect_api.rs:145`), which lets GET through. |
| `lite_does_not_serve_data_rights` | same | `profile_gate::lite_allows("/api/data/erase")` is false (`hq-web/src/profile_gate.rs:51`). |
| `no_tool_or_mcp_route_reaches_data_rights` | same | A copy of `no_tool_or_mcp_route_reaches_the_owner_only_memory_routes` (`hq-web/src/memory_api.rs:534`). It scans `hq-tools/src`, `hq-tools-coding/src`, `hq-tools-office/src`, `hq-tools-web/src`, `hq-mcp/src`, `hq-agent/src` and `hq-relay/src` for `api/data/`, `hq_rights` and `erase-request`. |
| `erase_needs_the_typed_phrase` | same | For a subject, the `confirm` field must equal the customer's name (trimmed, case-insensitive). For everything, it must equal the server constant `ERASE_EVERYTHING_PHRASE`. Anything else gives 422, and no request file is written. |
| `erase_answers_409_without_a_supervisor` | same | Without a service manager, the route writes nothing. It returns the `MANUAL_RESTART_HINT` style message (`hq-web/src/restart_api.rs:23`), so a request never waits for a restart that will not come. |
| `the_last_report_is_counts_only` | same | `GET /api/data/erase/last` returns the `ErasureReport` JSON with no text field. |

### PR 5: web and Android screens

| Test | File | Proves |
|---|---|---|
| `YourDataPage.test.tsx` | `apps/hq-web/src/components/settings/YourDataPage.test.tsx` | The page lists every place from `GET /api/data/places`. "Delete" stays disabled until the typed phrase matches. The confirm sheet shows the "older backups keep a copy" line. The customer notice has a copy button. |
| `wipe.test.ts` (extended) | `apps/hq-web/src/lib/wipe.test.ts` | `hq-search-recent` and the `hq-suite-comments:*` databases are now removed (they are missing from `apps/hq-web/src/lib/wipe.ts:14-16`). |
| `YourDataScreenTest` | `apps/android/app/src/test/kotlin/example/hq/spike/ui/settings/YourDataScreenTest.kt` | The same states on the phone. After an "everything" erase, `SavedCopy.clearAll`, the outbox and the `chat_drafts`/`chat_pins`/`spoken_threads` preferences are cleared. |

## 4. Every place a copy can be (enumerated from code)

Reach codes:

- **E**: erased by `erase_subject`
- **X**: erased only by `erase_everything`
- **N**: not reached, and the screen says so

### 4.1 SQLite (`vault.db`, `config.db_path()`)

The DB pass reaches every TEXT column of every ordinary table and every FTS5 table. The tables below are where a name is known to land today, from the migrations.

| Store | Created | Text that can hold a name | Reach and how |
|---|---|---|---|
| `chat_threads` | `hq-db/sql/013_chat_threads.sql:1` | `title`, `last_message_preview` | E, redact |
| `chat_messages` | `013:13`, `meta` in 060 | `content`, `meta` JSON | E, redact. The trigger at `116_chat_search.sql:22` updates `chat_fts`. |
| `chat_fts`, `fold_fts` (FTS5, own content) | `116_chat_search.sql:6`, `:31` | `content`, `summary` | E, via triggers, then `INSERT INTO x(x) VALUES('optimize')` |
| `thread_folds` + `thread_fold_embeddings` | `115_thread_folds.sql:6`, `116:50` | `summary`, vector | E. Matching folds are deleted (embeddings cascade). The fold is rebuilt from redacted messages later. |
| `memories` | `001_initial.sql:102` (+003, 058, 154, 162, 163) | `content`, `raw_text`, `summary`, `entities`, `topics`, `delta_summary` | E. Matching rows are deleted. `memories_fts` follows by trigger (`154_memory_index.sql:44-53`), and `memory_embeddings` cascades (`161_memory_embeddings.sql:6`). |
| `consolidations` | `001:113` | `insight` | E, matching rows deleted |
| `entity_nodes`, `entity_edges` | `058_memory_schema.sql:10`, `:20` | `canonical`, `display_name`, `relationship` | E. Matching nodes and their edges are deleted. |
| `memory_tombstones` | `160_memory_tombstones.sql:4` | hash only | not touched (holds no text) |
| `notes_fts` (FTS5, own content), `notes_fts_rows` | `001:2`, `151_notes_fts_rows.sql:8` | `path`, `title`, `content`, `tags` | E. Files changed by the file pass are re-reconciled (`reconcile.rs:373`) or removed (`reconcile.rs:270`). The generic pass is a backstop. Then optimise. |
| `embeddings`, `sync_state`, `vault_cache` | `001:11`, `001:19`, `010_vault_cache.sql:2` (+019) | vector, `path`, `content` | E. Rows for changed paths are deleted (`reconcile.rs:260-262`). The embedding worker rebuilds them from redacted text. |
| `note_prev` | `133:16` | full earlier note text | E, matching rows deleted |
| `note_provenance`, `note_review_events` | `092_note_provenance.sql:5`, `:36` | `path`, `review_reason`, `reason` | E, redact |
| `owner_approvals` | `113_owner_approvals.sql:4` | `args` (tool-call JSON) | E, redact |
| `hq_asks` | `069_hq_asks.sql:5` | `answer`, `error` | E, redact |
| `offer_schedule`, `offer_log`, `offer_later` | `121:2`, `128:7`, `128:41` | `line`, `reply`, `offer` | E, redact |
| `value_items` (inbox) | `025_value_items.sql:1` | `title`, `body`, `link` | E, redact |
| `dialog_alerts`, `owner_decisions` | `102:3`, `145:2` | `question`, `options`, `answer`, `chosen` | E, redact |
| `reminders` | `156_reminders.sql:4` | `title`, `note` | E, redact |
| `background_turns` | `034_background_turns.sql:4` | `prompt`, `result_text`, `blocked_detail` | E, redact |
| `subagent_runs`, `subagent_events` | `067_subagent_runs.sql:5`, `:42` | `goal`, `output_full`, `output_preview`, `error`, `next_action`, `blocker_reason`, `last_error` | E, redact |
| `harness_sessions`, `harness_session_events` | `031:3`, `064:8` | `label`, `goal`, `done_criteria`, `last_snapshot`, `detail` | E, redact |
| `tasks`, `task_comments`, `task_checkpoints`, `task_audit` | `044_tasks.sql:24`, `:46`, `084:13`, `084:26` | `title`, `description`, `body`, `summary`, `next_step` | E, redact |
| `task_verdicts` (append-only) | `095_task_verification.sql:7`, triggers `:44`, `:49` | `observations`, `criteria`, `reasons` | E, redact. In one transaction: drop `task_verdicts_no_update`, update, recreate it from the same SQL text. Covered by its own test. |
| `tool_usage` | `015_tool_usage.sql:1` | `error_msg` | E, redact |
| `vault_health_runs`, `vault_repairs` | `153:8`, `158:7` | `report`, `fixes` JSON | E, redact |
| `link_captures`, `sandbox_grants`, `thread_seen_urls` | `117:2`, `148:5`, `140:3` | `url`, `reason`, `helper_reason`, `decision_note` | E, redact |
| `task_outcomes`, `usage_daily` (usage ledger) | `012_task_outcomes.sql:5`, `078:19` | `task_hint` only | E, redact (no prompt text is stored there) |
| Free pages and WAL frames | `hq-db/src/pool.rs:15-22` (`auto_vacuum=INCREMENTAL`, no `secure_delete`), WAL at `:111` | old page images | E. The erase connection sets `PRAGMA secure_delete=ON`, then runs `PRAGMA wal_checkpoint(TRUNCATE)`, a full `VACUUM`, and `wal_checkpoint(TRUNCATE)` again. Today only `incremental_vacuum(2000)` runs (`hq-cli/src/commands/start/daemon/tasks_slow/cleanup.rs:151`), so this step is required. |
| `~/.hq/search_state.db` | `hq-tools-web/src/web/state.rs:24` | key-value state. The header says no queries are stored. | Byte-scanned. A hit is reported as binary. X deletes it. |
| `V/_embeddings/*.db` | created at `hq-cli/src/commands/install.rs:19` (no writer found) | unknown | Byte-scanned and reported. X. |

### 4.2 Files

`V` is the vault.

| Place | Writer | Reach |
|---|---|---|
| `V/_data/books/customers.md`, `ledger.md`, stale temp files | B:`crates/hq-books/src/store.rs:20-21` | E. `remove_customer` runs first, then the text pass covers prose the owner typed into the notes. |
| Originals: `V/_data/books/originals/c<id>/` | no writer yet (see Open question 1) | E, removed as a folder |
| `V/Notebooks/**` (owner notes, insight notes `Notebooks/Memories/*`) | `hq-memory/src/consolidator.rs:578` | E, redact and rename, then reconcile |
| `V/_threads/*.jsonl`, including `_threads/active` and `_threads/archived` (never trimmed) | `hq-agent/src/threads.rs:37`, trim at `:153` | E |
| `V/_system/MEMORY.md`, `USER.md`, `notif-gate-log.jsonl`, `decision-shadow/*.jsonl`, `pending-emails.json` | `consolidator.rs:227`, `hq-daemon/src/user_model.rs:28`, `hq-daemon/src/notif_gate.rs:126`, `hq-llm/src/decision.rs:397`, `hq-daemon/src/email_triage.rs:17` | E |
| `V/_graph/*.md`, `V/_graph/_archive/*.md` (never pruned) | `hq-memory/src/concept_pages.rs:162` | E, redact and rename |
| `V/_archive/memories/*.jsonl`, `V/_archive/originals/**` | `hq-tools/src/vault/import.rs:949` | E (text files only) |
| `V/_trash/**` (30-day day folders) | `hq-vault/src/reorg.rs:256`, purge at `:589` | E |
| `V/_data/spill/**` (full tool outputs, 7 days) | `hq-tools/src/spill.rs:53` | E |
| `V/_mailboxes/**`, `V/_events/**` | `hq-core/src/mailbox.rs:44`, `hq-daemon/src/agent_worker.rs:160` | E |
| `V/Exports/**`, `V/_system/outputs/**` | `hq-tools/src/convert.rs:384`, `hq-tools/src/deliver.rs:178`, `hq-tools-web/src/imagegen.rs:169` | E for text. Images and PDFs are N (binary, reported). |
| `V/_media/**` (chat uploads and relay media) | `hq-web/src/chat_uploads.rs:87`, `hq-relay/src/discord/media.rs:47`, `hq-relay/src/telegram/media.rs:122` | E for text files and names. Pictures and PDFs are N (binary, reported by count). |
| `V/_data/suite/**`, `V/_media/cas/**` | `suite/hq-suite-store/src/paths.rs:7` | E for text. Binary is N. |
| Service logs `~/Library/Logs/hq-agent.log`, `hq-agent.error.log`, `hq-host.log`, `hq-bridge.log` (Linux: the `agent-hq-*` units' log folder) | `hq-cli/src/commands/service.rs:179-189`, `host_install.rs:183`, `bridge_setup.rs:138`. No rotation. Raw WS text is logged at `hq-web/src/ws/mod.rs:144`. | E, rewritten in place. Truncate and write, so launchd's `O_APPEND` descriptor keeps working. |
| `~/.hq/logs/web.log` | `hq-cli/src/commands/web.rs:925` | E, in place |
| `~/.hq/run/host/session.json` | `hq-host/src/state.rs:112` | E |
| Desktop `logs/host.log` | `hq-desktop/src/desktop.rs:22` | E, when the path resolves (Open question 4) |
| Backups `backup.dir/hq-backup-*.hqbak` | `hq-backup/src/archive.rs`, kept newest `keep` (`retention.rs:77`, default 7, `hq-core/src/config/backup.rs:38`) | **N**: "Older backups keep a copy until they are replaced." |
| Update snapshots `…/update-snapshots/vault-*.db`, `<db>.pre-restore` | `hq-update/src/engine.rs:763`, `hq-update/src/dbops.rs:43` | N, said on the screen |
| Suite cold-storage sink and peer copies | `suite/hq-suite-sinks/src/lib.rs`, `hq-suite-adapter/src/peer.rs:3` | N |
| Paired machines, phone exports, safe-mode zips | `apps/android/app/src/main/kotlin/example/hq/spike/safe/NotesCopy.kt:76` | N |
| Model providers, chat apps, email | text sent out in turns | N: "What you sent to a model provider or a chat app stays with them." |
| Other tools' own stores (other harness CLIs' transcripts, `opencode.db`, the copilot session store, read only at `hq-tools/src/harness_usage_collect.rs:374`) | not HQ's | N |
| Browser caches | `apps/hq-web/src/lib/offlineCache.ts:15`, `outbox.ts:36`, `draftStore.ts:11`, `sw.ts:13`, `commentCache.ts:15`, `search.ts:110` | This browser is wiped after the erase (`wipe.ts:99`, plus the two missing keys). Other browsers are N until they sign in again. |
| Phone app storage outside `hqhome` | `apps/android/app/src/main/kotlin/example/hq/spike/data/SavedCopy.kt:12`, `capture/Outbox.kt:78`, `ui/chat/ChatViewModel.kt:121`, `ui/chat/NoteExporter.kt:40` | Cleared on the phone that asked. Other phones are N. |
| Sync | none in HQ: `hq-bridge` and `hq-net` are tunnels. An external sync tool pointed at the vault copies everything, `_data` included. | N |
| Disk blocks, swap, SSD remnants | n/a | N: "Use full-disk encryption." |
| Other spellings, nicknames, phone numbers | n/a | N: "Only this exact name is searched." |

### 4.3 How "everything" is defined

`erase_everything` removes:

- every entry under the vault root
- `~/.hq/logs`
- `~/.hq/run` (except the report)
- `~/.hq/search_state.db`
- the service log contents (truncated)

It keeps:

- `~/.hq/config.yaml` and the key files, so HQ still starts
- backups, whatever their folder, matched with `is_backup_name`

Web sign-in tokens live in the database, so the owner signs in again afterwards. The screen says this.

## 5. Files to change

### Lane A: Rust (one worker, PRs 1 to 4 in order)

**New crate `crates/hq-rights/`** (PR 1, grown in PRs 2 and 3)

- `Cargo.toml` dependencies:
  - `hq-books` (path, from B)
  - `hq-db`, `hq-core`, `hq-backup` (for `retention::is_backup_name` and `EXTENSION`, `hq-backup/src/retention.rs:9,42`)
  - `hq-suite-xlsx` and `hq-suite-md` (PR 2)
  - `rusqlite`, `regex`, `serde`, `serde_json`, `chrono`, `sha2`, `thiserror`, `rand` (for the nonce)

  No `tracing` dependency: the crate never logs, so it cannot log a name. Dev dependency: `tempfile`.
- `src/lib.rs`: module list and re-exports.
- `src/places.rs`: `pub enum Place` (one variant per row of section 4) and `pub const PLACES: &[PlaceInfo]`.
- `src/roots.rs`: `Roots`. The library never reads environment variables or `$HOME`; callers build `Roots`.
- `src/needle.rs`: case-insensitive matching, built from `regex::escape`, with `(?i)` and the JSON-escaped variant.
- `src/db_pass.rs`: schema walk, redact, delete derived rows, trigger handling, optimise, vacuum.
- `src/file_pass.rs`: walk, UTF-8 check, size cap, in-place versus atomic rewrite, rename, backup skip.
- `src/scan.rs`, `src/erase.rs`, `src/request.rs`, `src/report.rs`, `src/error.rs`.
- `src/export.rs` (PR 2) and `src/everything.rs` (PR 3).
- `tests/no_trace.rs`, `db_pass.rs`, `text_pass.rs`, `scan.rs`, `places.rs`, `boundary.rs`, `export.rs`, `everything.rs`, plus `tests/common/mod.rs` to build the fixture with real migrations through `Database::open`.
- `CLAUDE.md`, which states these rules:
  - never log or return text
  - the DB pass is schema-driven
  - a new place means a new `Place` variant, a docs row and a string
  - only the owner's routes and an interactive CLI call this crate

**Workspace**

- Root `Cargo.toml`: add `crates/hq-rights` to `members` and `hq-rights` to `[workspace.dependencies]`. `Cargo.lock` is regenerated, never merged by hand (`scripts/resolve-generated.sh`).
- Root `CLAUDE.md`: one row in "Where things live" (`crates/hq-rights/CLAUDE.md | Export and deletion of the owner's data`). Keep it under 20 KB (`python3 scripts/claude-md-check.py`).
- Check `scripts/ci/` and `tests/` for lists of every crate. WS5 already greps for `hq-finance`; add `hq-rights` wherever `hq-books` appears.

**CLI (`crates/hq-cli`)**

- `src/cli.rs:336-340`: next to `Finance`, add `Books { #[command(subcommand)] command: commands::books::BooksCommand }` and `Data { #[command(subcommand)] command: commands::data::DataCommand }`.
- `src/dispatch.rs:88-89`: add `Commands::Books { .. } | Commands::Data { .. }` to the same no-network group as `Finance`. Add the dispatch lines next to `:277`.
- `src/commands/mod.rs:99`: `pub mod books; pub mod data;`.
- `src/commands/books.rs` (new):
  - `forget <cN>`: runs `scan` and prints counts per place. Asks for the customer's name to be typed on the terminal. Writes the request. Restarts HQ through the same path as `hq restart`, or carries out the request directly if HQ is not running.
- `src/commands/data.rs` (new):
  - `export <dir>`
  - `erase-everything`, which asks for `ERASE_EVERYTHING_PHRASE`
  - `places`, which prints the table

  There is no `--yes` flag. `fn confirm(expected: &str, input: &mut dyn BufRead, is_tty: bool) -> anyhow::Result<()>` refuses when `!is_tty` or when `HQ_SESSION_ID` is set.
- `src/commands/start/mod.rs:23-27`: before `Database::open`, call `hq_rights::carry_out_pending(&roots_from(config))?`. When no request file exists, this is one `stat` and nothing else, so stock HQ is unchanged.

**Web (`crates/hq-web`)** (PR 4)

- `src/data_rights_api.rs` (new): routes and the `require_sign_in_always` layer.
- `src/lib.rs:26` area: `mod data_rights_api;`.
- `src/router.rs:710` area: `let data = data_rights_api::routes(Router::new()).route_layer(from_fn_with_state(state.clone(), data_rights_api::require_sign_in_always));`, merged like `finance`.
- Restart through `hq_core::daemon_restart::request_restart` (`hq-core/src/daemon_restart.rs:30`), guarded by `restart_api::detect_supervisor` (`hq-web/src/restart_api.rs:31`).
- `Cargo.toml`: add `hq-rights`.

**Docs and changelog**

- `docs/data-rights/README.md`: the places table from section 4 in plain words, the customer notice, the confirmation flow, and "Not built yet".
- Add a link from B:`docs/books/README.md`, section "Data rights". The WS5 owner owns that file, so coordinate. If it is not merged yet, the link is a follow-up in PR 1.
- `changelog.d/data-rights.feature.md`, one per PR that a user would notice (PRs 1, 2, 3 and 5).
- `docs/techdebt/data-rights-other-spellings.md`: exact name only. `docs/techdebt/data-rights-binary-originals.md`: pictures are not read.

### Lane B: web and Android (one worker, PR 5, after PR 4 is merged or rebased onto)

- `apps/strings/en.yaml`: a new block `data_rights_*`. It includes `data_place_<key>_title` and `_reach` for every `Place`, plus:
  - `data_rights_notice`, the customer notice
  - `data_rights_backups_keep_copy`
  - `data_rights_erase_everything_phrase`, which must equal the Rust constant; a test compares them
  - the button and confirm words

  Then run `bun scripts/strings/build.ts` and commit `en.yaml`, `apps/hq-web/src/strings/en.gen.ts` and `apps/android/app/src/main/res/values/strings_catalogue.xml` together.
- Web:
  - `apps/hq-web/src/routes/settings/your-data.tsx` (new route; `routeTree.gen.ts` is regenerated)
  - `apps/hq-web/src/components/settings/YourDataPage.tsx` and its test
  - `apps/hq-web/src/lib/settingsGroups.ts`: one entry, shown only when `GET /api/data/places` says `books: true`
  - `apps/hq-web/src/lib/wipe.ts:14-16`: add `hq-search-recent`, then enumerate and delete `hq-suite-comments:*` databases
  - call `wipeBrowser` (`wipe.ts:99`) when `/api/data/erase/last` reports done
- Android:
  - `apps/android/app/src/main/kotlin/example/hq/spike/ui/settings/YourDataScreens.kt` (new)
  - an entry in `SettingsScreens.kt` next to `SettingsPage.Finance -> FinancePage()` (`:222`)
  - the clears in `SavedCopy.kt`, `Outbox.kt` and the preferences listed in section 4.2
  - "export as files" reuses `safe/NotesCopy.kt:76`; the spreadsheet is a download of `/api/data/export/books.xlsx`

### Ownership

| Lane | Owns |
|---|---|
| A | `crates/hq-rights/**`, `crates/hq-cli/src/{cli.rs,dispatch.rs,commands/mod.rs,commands/books.rs,commands/data.rs,commands/start/mod.rs}`, `crates/hq-web/src/{data_rights_api.rs,router.rs,lib.rs}`, `crates/hq-web/Cargo.toml`, `crates/hq-cli/Cargo.toml`, root `Cargo.toml`/`Cargo.lock`/`CLAUDE.md`, `docs/data-rights/**`, `changelog.d/`, `docs/techdebt/` |
| B | `apps/strings/en.yaml` and its generated outputs, `apps/hq-web/src/**` listed above, `apps/android/**` listed above |
| Neither | `crates/hq-books/**` (WS5). This plan needs no change there. `crates/hq-finance/**`. |

## 6. New types and signatures (`hq-rights`)

```rust
pub struct Roots {
    pub vault: PathBuf,            // config.vault_path
    pub db: PathBuf,               // config.db_path()
    pub hq_home: PathBuf,          // HqConfig::hq_dir(), hq-core/src/config/mod.rs:919
    pub log_files: Vec<PathBuf>,   // service + host + bridge + desktop logs that exist
    pub backup_dir: Option<PathBuf>, // config.backup.dir, never written
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Place { Books, Originals, Chat, ChatSearch, Memory, MemorySearch, Embeddings, NoteIndex,
    NoteHistory, Inbox, Tasks, Approvals, AgentRuns, ToolErrors, Notes, Threads, Trash, Spill,
    Media, Exports, Logs, DbFreePages, Backups, UpdateSnapshots, Sinks, OtherMachines,
    Providers, OtherBrowsers, Sync, Disk, OtherSpellings }

pub struct PlaceInfo { pub place: Place, pub reach: Reach, pub source: &'static str /* file:line */ }
pub enum Reach { Erased, OnlyEverything, NotReached }
pub const PLACES: &[PlaceInfo];

#[derive(Serialize, Deserialize)]
pub enum EraseKind { Subject(hq_books::CustomerId /* "c12" */), Everything }
#[derive(Serialize, Deserialize)]
pub struct EraseRequest { pub kind: EraseKind, pub nonce: String, pub asked_at: DateTime<Utc> }
pub const REQUEST_REL: &str = "run/erase-request.json";   // under hq_home
pub const REPORT_REL: &str = "run/erase-report.json";

#[derive(Debug, Default, Serialize)]
pub struct ScanReport { pub hits: BTreeMap<Place, usize>, pub binary_files_with_name: usize,
    pub files_too_large: usize, pub not_reached: Vec<Place> }
#[derive(Debug, Default, Serialize)]
pub struct ErasureReport { pub kind: &'static str, pub books: hq_books::Removal /* store.rs:27 */,
    pub changed: BTreeMap<Place, usize>, pub renamed: usize, pub binary_files_with_name: usize,
    pub remaining_text_hits: usize /* must be 0 */, pub not_reached: Vec<Place>,
    pub finished_at: DateTime<Utc> }

pub fn scan(roots: &Roots, who: hq_books::CustomerId) -> Result<ScanReport, Error>;
pub fn request(roots: &Roots, kind: EraseKind) -> Result<(), Error>;   // writes REQUEST_REL, 0600
pub fn carry_out_pending(roots: &Roots) -> Result<Option<ErasureReport>, Error>;
pub fn erase_subject(roots: &Roots, who: hq_books::CustomerId) -> Result<ErasureReport, Error>;
pub fn erase_everything(roots: &Roots) -> Result<ErasureReport, Error>;
pub fn export_all(roots: &Roots, out: &Path) -> Result<ExportReport, Error>;   // PR 2
pub fn books_workbook(vault: &Path) -> Result<Vec<u8>, Error>;                 // PR 2, for the route
pub const ERASE_EVERYTHING_PHRASE: &str = "delete everything";

#[derive(Debug, thiserror::Error)]   // variants carry ids and Place keys only
pub enum Error { Io(std::io::ErrorKind), Db(&'static str), Books(hq_books::Error),
    UnknownCustomer(hq_books::CustomerId), UnsafeRoot(&'static str), NoBooks }
```

### `erase_subject` order (each step can be run again)

1. Load the name with `Books::customers()` (B:`store.rs:184`). Build the needle. Hold it only in this stack frame.
2. `Books::remove_customer(id)` (B:`store.rs:330`). Remove `_data/books/originals/<id>/`.
3. Run the DB pass in one `IMMEDIATE` transaction, with `PRAGMA secure_delete=ON` on the connection:
   1. Delete matching rows in `memories`, `consolidations`, `thread_folds`, `entity_nodes` (and their edges) and `note_prev`.
   2. For every ordinary table and every FTS5 table (`sqlite_master`, skipping FTS shadow tables `*_data`, `*_idx`, `*_content`, `*_docsize`, `*_config`), for each column of TEXT affinity: select rows where `instr(lower(col), lower(?))`, replace in Rust with the needle regex, and write the result back.
   3. Handle the `task_verdicts` trigger as described in section 4.1.
4. Run the file pass over `vault`, `hq_home` and `log_files`:
   - Skip the live database files (handled in step 3) and backup-named files.
   - A file over 64 MiB is counted, not read.
   - A file that is not UTF-8 is byte-searched and only counted.
   - Files are rewritten with an atomic replace that keeps the mode. Files in `log_files` and `*.log` are rewritten in place.
   - Renames go deepest first.
5. For each changed or renamed path under `Notebooks/`: `remove_path_everywhere` the old path, `reconcile_path` the new one, and delete its `embeddings` row.
6. Optimise every FTS5 table, run `wal_checkpoint(TRUNCATE)`, `VACUUM`, and `wal_checkpoint(TRUNCATE)` again.
7. Run `scan` again. If text hits remain, keep the request file for the next start and report it. Otherwise write `REPORT_REL` and delete the request file.

## 7. Build footprint

**PR 1** compiles `hq-rights`, `hq-books` (B), `hq-db`, `hq-core`, `hq-backup` and `hq-cli`.

- Gates: `cargo nextest run -p hq-rights -p hq-cli` and `cargo clippy -p hq-rights -p hq-cli --all-targets -- -D warnings`.
- `hq-cli` is in the gate because it drags in most of the workspace. Run its full build once at the end, not in the inner loop.

**PR 2** adds `hq-suite-xlsx` and `hq-suite-md`, which are already in the workspace.

**PR 3** has no new crates.

**PR 4** adds `hq-web`.

**PR 5** has no Rust. Run `cd apps/hq-web && bun install && bun run build && bun test`. For Android, run the module unit tests (the worker runs gradle only if the disk allows; otherwise that check is reported as unverified).

The full workspace gates in root `CLAUDE.md` run once before each PR opens. No new third-party crate is added.

## 8. Security and privacy boundaries (each is a test above)

| Boundary | Test |
|---|---|
| No model can call any of this. There is no tool and no MCP name. `hq-rights` is not a dependency of any model-facing crate. The routes are not named in tool, agent, MCP or relay source. | `no_model_facing_crate_depends_on_hq_rights`, `no_tool_or_mcp_route_reaches_data_rights` |
| A model's shell cannot use the routes on a no-sign-in install, GET included, because GET returns names and the workbook. | `data_routes_need_sign_in_even_for_get` |
| A model's shell cannot use the CLI: it needs a terminal and a typed phrase, has no `--yes`, and refuses inside harness sessions. | `cli_erase_refuses_without_a_terminal` |
| Lite never serves it. | `lite_does_not_serve_data_rights` |
| The server checks the typed phrase, not only the UI. | `erase_needs_the_typed_phrase` |
| Vault tools can never write the request. It lives in `~/.hq/run/`, outside the vault, and vault tools write only inside it (`hq-tools/src/write_policy.rs:27`). | covered by the location; reviewed in PR 1 |
| No name in logs, errors, reports or the request. | `reports_and_errors_carry_no_name`, `the_request_file_carries_no_name`. The crate has no `tracing` dependency. |
| Export never puts names where tools or the index walk. | `export_refuses_a_target_inside_the_vault`, `export_leaves_out_keys_and_the_database` |
| Spreadsheet injection. | `csv_cells_cannot_become_formulas`, `a_name_starting_with_equals_is_text_in_the_workbook` |
| Delete everything cannot escape the vault. | `everything_refuses_a_vault_that_is_home_or_root`, `a_symlink_out_of_the_vault_is_removed_not_followed` |
| Backups are never touched by either erase. | `backups_are_left_and_named` |

**Not defended.** A harness with an unsandboxed shell running as the owner's user can already delete the vault with `rm`. That is outside HQ's boundary and is said in `docs/data-rights/README.md`.

## 9. Confirmation flow (screen and CLI)

1. The owner picks a customer. A preview shows "This name appears in: 3 chat messages, 1 memory, 2 notes, 4 log lines …" from `ScanReport`, as counts only.
2. Below it is the "Not reached" list from `not_reached`. The first line is always "Older backups keep a copy until they are replaced."
3. A field asks the owner to type the customer's name. For everything, they type the phrase.
4. "Delete for good" writes the request and restarts HQ. After the restart, the page reads `/api/data/erase/last` and shows the counts, plus `remaining_text_hits` when it is not zero, and wipes this browser.

**The customer notice** (string `data_rights_notice`, with a copy button):

> "We keep your name and payments in our own books on our own device; ask us any time for a copy, or to delete them (older backups we keep are replaced over time)."

## 10. Risks

- **Over-redaction.** A name that is also a common word (for example "May") would be redacted everywhere.
  - Mitigation: the preview counts first.
  - `scan` refuses names shorter than 4 characters and reports `Error::NameTooShort`. That variant is added to `Error`; the owner can still use the books-only removal.
- **Rewriting owner notes changes their content.** This is intended, and the preview shows the note count. Renamed notes break wiki links that named the person, which is also intended.
- **`task_verdicts` trigger juggling.** It is done in one transaction with the original SQL text. If the trigger text ever changes in a migration, the test catches the drift by asserting the update still aborts afterwards.
- **VACUUM cost on a large database** needs about twice the database size in free disk.
  - `scan` reports the database size.
  - The erase refuses up front with `Error::Io(StorageFull)` if free space is below 2x, before touching anything.
- **Log rewrite race.** It is minimal because the erase runs before the daemon starts. The host and bridge services may still be writing; at worst a line is lost during the in-place rewrite.
- **WS5 drift.** If `Row` gains a field, `export_has_one_column_per_row_field` stops compiling, which is the intended signal. If `remove_customer` changes signature, PR 1 changes with it.
- **Unicode case.** SQLite's `lower()` is ASCII only, so the SQL prefilter can miss `É` against `é`. To close that, the prefilter also matches the needle as written, and the final rescan uses the full regex, so a miss shows up as `remaining_text_hits > 0` and is never silent.

## 11. Open questions, with the default taken

1. **What are "originals" for books?** Nothing in B writes them today.
   - Default: the reserved folder `_data/books/originals/c<id>/`, which is removed whole.
   - Pictures attached in chat (`_media`) cannot be searched and are listed as not reached.
2. **Redact, or delete whole chat messages and notes?**
   - Default: redact in place. Delete only derived rows (memories, insights, folds, earlier note text, embeddings), which are rebuilt from the redacted text.
3. **Should "everything" include `~/.hq/config.yaml` and the keys?**
   - Default: no. HQ must still start. The screen says "Your settings and provider keys stay on this device."
4. **Desktop log path** (`hq-desktop/src/desktop.rs:22`): the base folder was not verified.
   - Default: include it in `log_files` when it exists, and verify it in PR 1.
5. **Erase without a service manager** (Docker, or a plain `hq start`).
   - Default: the web route answers 409 with a hint. The CLI carries out the request directly when HQ is not running.
6. **Who sees the page?**
   - Default: the settings entry appears only when `_data/books/customers.md` exists. The CLI commands are always present, and their help text is the only change stock HQ shows.

## 12. Not built

- Erasing from backups, update snapshots, sinks, paired machines, other browsers and phones, model providers, or chat apps. They are listed as not reached.
- Matching other spellings, phone numbers or faces in pictures, and OCR of originals.
- A model-facing tool or chat command for any of this, ever.
- Scheduled or automatic deletion and retention policies.
- Encrypting the vault at rest.
- Legal wording. The notice is plain words, not compliance advice.

## 13. PR split

1. **`feat(rights): delete one customer everywhere`** (Lane A): crate core, places, `hq books forget`, the start hook, docs, the CI gate.
2. **`feat(rights): export everything as files and a spreadsheet`** (Lane A): `export_all`, `books_workbook`, `hq data export`.
3. **`feat(rights): delete everything`** (Lane A): `erase_everything`, `hq data erase-everything`.
4. **`feat(web): owner-only data rights routes`** (Lane A).
5. **`feat(apps): Your data page on web and phone`** (Lane B): strings, page, wipe fixes, Android screen, the customer notice.
