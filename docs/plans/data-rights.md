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
2. Delete one subject (one customer): HQ removes the customer records from the books and lists every other place that mentions them, so the person can edit or delete those themselves.
3. Delete everything.

Before each action they see what it reaches and what it does not. The screen says plainly that older backups keep a copy. A one-line notice the owner can send to their customers is provided. A page lists every place a copy can be.

## 2. The shape, in one paragraph

A new library crate, `crates/hq-rights`, holds these things:

- the inventory of places (`PLACES`)
- a read-only `scan`, which counts where a name appears
- a read-only `locate`, which lists what the person can open, edit or delete
- `erase_subject`, which removes the customer records only (built)
- `erase_everything` and `export_all` (planned, not built)

The CLI and owner-only web routes will call it. Nothing calls it yet.

**Owner decision.** HQ erases only what it can erase exactly: the customer records in `hq-books`. It never rewrites, renames or deletes free text, notes, database rows outside the books, files or logs. Everything else that mentions the person is listed, and the person acts on that list.

Erasing a subject means:

1. The customer must be in the books and the typed name must match. `Books::remove_customer` then removes the exchange snapshots first (every customer's: each holds the whole ledger), then the ledger rows, then the customer line, so a crash always leaves the customer there to prompt a rerun.
2. `locate` lists, in memory only, the files, notes, chat threads, memories, tasks and reminders that hold the name as a whole word. Database files, indexes, embeddings, logs and run state are only counted.
3. Published workbooks are counted, never deleted. Because the sweep forgets all snapshots, every published ledger workbook must be deleted or published again by hand, and a count of 0 does not mean none exist.

`erase_subject` ends `Remaining` (the normal result: the records are gone and everything HQ can open was looked at) or `Incomplete`. There is no "verified clean" outcome, because HQ cannot prove a person is gone everywhere.

"Delete everything" stays planned. It would run before HQ opens the database, from a request file in `~/.hq/run/` that holds the word "everything", never a name, so no live session, relay or log writer can copy data back (`hq-cli/src/commands/start/mod.rs:27`).

Nothing in this design is reachable from a tool, the MCP gateway, chat, or Lite.

## 3. Done when (each line is a named test)

### PR 1: hq-rights core, erase the customer records, locate, places (built)

| Test | File | Proves |
|---|---|---|
| `a_clean_erase_is_remaining_and_leaves_the_other_customer` | `crates/hq-rights/tests/erase.rs` | The customer line is gone, another customer is untouched, and the outcome is `Remaining`, not a failure. |
| `a_wrong_typed_name_or_id_changes_nothing` | same | A mismatched name is refused and the tree hash is the same before and after. An id that never existed is refused. |
| `a_hand_edit_on_another_customer_line_does_not_block_the_erase` | same | The precondition reads the `id` and `name` columns of the one line only. |
| `a_customer_line_whose_name_cannot_be_read_is_refused_untouched` | same | An unreadable own name refuses, nothing changed. |
| `no_database_root_ends_incomplete` | same | Without a database root the outcome is `Incomplete`. |
| `a_note_that_mentions_the_person_is_listed_and_never_touched` | same | A note is listed by relative path and its bytes are unchanged. |
| `whole_words_are_listed_and_longer_words_are_counted_apart` | same | "Ann" lists "Ann paid" and only counts "annual". |
| `database_things_are_listed_by_what_the_person_can_open` | same | A chat thread is listed by id, an unmapped table is counted as not editable. |
| `a_database_hit_is_one_item_and_never_the_database_file` | same | The database file is never listed as an editable item. |
| `logs_are_counted_and_never_listed` | same | Logs are counted as not editable. |
| `a_cut_list_says_so_and_is_never_complete` | same | The list stops at `MAX_ITEMS`, says so, and hits past the cut are still counted. |
| `locate_is_read_only_and_its_debug_shows_no_name` | same | Hashes and mtimes are unchanged, and `Debug` shows counts only. |
| `a_published_workbook_is_counted_never_deleted_and_is_remaining` | same | The workbook file survives, the snapshot is swept, the count is 1. |
| `a_real_backup_is_remaining_and_a_lookalike_is_read` | same | A file with the backup magic is counted and not opened. A lookalike is read. |
| `an_unreadable_book_line_is_incomplete` | same | A shifted line naming the id is left and makes the outcome `Incomplete`. |
| `a_customer_already_gone_is_read_only` | same | A second call lists and reports and changes nothing. |
| `links_met_in_a_root_are_counted_not_followed` | same | Links are counted in `Located` and never followed. |
| `a_crash_between_steps_always_leaves_the_customer_to_prompt_a_rerun` | `crates/hq-books/tests/hardening.rs` | A failure before each of the three removal steps leaves the customer listed. |
| `ledger_rows_of_a_hand_deleted_customer_line_are_still_removed` | same | A ledger row naming the id counts as the id having existed. |
| `scan_changes_nothing` | `crates/hq-rights/tests/scan.rs` | The hash of every file under the fixture, the database included, is the same before and after `scan`. |
| `reports_and_errors_carry_no_name` | same | `Debug` and `serde_json` of `ScanReport` never contain the name. |
| `manifest_has_no_path_to_a_model_or_the_network` | `crates/hq-rights/tests/boundary.rs` | The same check as `hq-finance/tests/boundary.rs`. |
| `every_place_has_words` | `crates/hq-rights/tests/places.rs` | Every `Place` key has words in `apps/strings/en.yaml` and a row in `docs/data-rights/README.md` (planned with the screens). |

Planned with the CLI and the "delete everything" request: `the_request_file_carries_no_name`, `cli_erase_refuses_without_a_terminal` (`confirm(phrase, reader, is_tty=false)` returns `Err`, as does a call with `HQ_SESSION_ID` set, `hq-tools/src/harness_session/origin.rs:31`), and `no_model_facing_crate_depends_on_hq_rights`.

#### 3.1 What the tests never do

Every test passes its roots through the guard in `tests/common.rs`: each root must exist inside the system temporary folder (canonicalized, and not a link), or the test panics before any call.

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

- **C**: removed by `erase_subject` (the customer records in the books only)
- **L**: listed by `locate` as something the person can open, edit or delete; HQ changes nothing
- **K**: counted by `locate` and `scan` but never listed (nobody can edit it by hand)
- **X**: removed only by `erase_everything` (planned)
- **N**: not reached, and the screen says so

### 4.1 SQLite (`vault.db`, `config.db_path()`)

The table pass reads every stored column of every table from the schema at run time, so a table added later is reached without a list. A hit in a table below is listed under the thing the person can open (`locate_db.rs`, mapped from the code that deletes each kind of thing). A hit in any other table is **K**. The database file and its side files are **K** too, never listed as a file.

| Tables | Thing the person opens | Reach |
|---|---|---|
| `chat_threads`, `chat_messages`, `thread_folds`, `topics`, `topic_messages`, `topic_folds`, `topic_fold_messages`, `topic_events`, `topic_tag_aliases` | chat thread, by thread id (no code deletes a thread yet; messages, folds and topics go with it; a topic is a view over the main chat, so deleting a message removes its topic rows by cascade) | L |
| `tasks`, `task_comments`, `task_events`, `task_checkpoints` | task, by display id (`tasks/archive.rs::purge_task` removes them together) | L |
| `memories` | memory, by number (`hq-memory/src/forget.rs`) | L |
| `reminders` | reminder, by id (`reminders.rs::cancel`) | L |
| `vault_cache`, `note_prev`, `note_provenance`, `link_captures` | note, by vault path | L |
| Every other table: embeddings, search indexes, verdicts, approvals, runs, usage rows, counters and the like | nothing a person can edit | K |
| Free pages and WAL frames | old page images; HQ never vacuums or rewrites the database here | N |
| `~/.hq/search_state.db`, `V/_embeddings/*.db` | binary files, read as bytes | K |

### 4.2 Files

`V` is the vault.

| Place | Writer | Reach |
|---|---|---|
| `V/_data/books/customers.md`, `ledger.md`, stale temp files | B:`crates/hq-books/src/store.rs:20-21` | C. `remove_customer` removes the customer's rows and line, the stale temp files and every exchange snapshot. Prose the owner typed into these notes is L. |
| Originals: `V/_data/books/originals/c<id>/` | no writer yet (see Open question 1) | L (not removed) |
| `V/Notebooks/**` (owner notes, insight notes `Notebooks/Memories/*`) | `hq-memory/src/consolidator.rs:578` | L |
| `V/_threads/*.jsonl`, including `_threads/active` and `_threads/archived` (never trimmed) | Nothing writes these any more (2026-12-06); old files stay on disk and the erase still removes them (`hq-rights/src/files.rs`) | L |
| `V/_system/MEMORY.md`, `USER.md`, `notif-gate-log.jsonl`, `decision-shadow/*.jsonl`, `pending-emails.json` | `consolidator.rs:227`, `hq-daemon/src/user_model.rs:28`, `hq-daemon/src/notif_gate.rs:126`, `hq-llm/src/decision.rs:397`, `hq-daemon/src/email_triage.rs:17` | L |
| `V/_graph/*.md`, `V/_graph/_archive/*.md` (never pruned) | `hq-memory/src/concept_pages.rs:162` | L |
| `V/_archive/memories/*.jsonl`, `V/_archive/originals/**` | `hq-tools/src/vault/import.rs:949` | L |
| `V/_trash/**` (30-day day folders) | `hq-vault/src/reorg.rs:256`, purge at `:589` | L |
| `V/_data/spill/**` (full tool outputs, 7 days) | `hq-tools/src/spill.rs:53` | L |
| `V/_mailboxes/**`, `V/_events/**` | `hq-core/src/mailbox.rs:44`, `hq-daemon/src/agent_worker.rs:160` | L |
| `V/Exports/**`, `V/_system/outputs/**` | `hq-tools/src/convert.rs:384`, `hq-tools/src/deliver.rs:178`, `hq-tools-web/src/imagegen.rs:169` | L for text and names. Images and PDFs are N (compressed, not read). |
| `V/_media/**` (chat uploads and relay media) | `hq-web/src/chat_uploads.rs:87`, `hq-relay/src/discord/media.rs:47`, `hq-relay/src/telegram/media.rs:122` | L for text files and names. Pictures and PDFs are N. |
| `V/_data/suite/**`, `V/_media/cas/**` | `suite/hq-suite-store/src/paths.rs:7` | L for text. Binary is N. |
| Service logs `~/Library/Logs/hq-agent.log`, `hq-agent.error.log`, `hq-host.log`, `hq-bridge.log` (Linux: the `agent-hq-*` units' log folder) | `hq-cli/src/commands/service.rs:179-189`, `host_install.rs:183`, `bridge_setup.rs:138`. No rotation. Raw WS text is logged at `hq-web/src/ws/mod.rs:144`. | K: counted, never listed, never rewritten. |
| `~/.hq/logs/web.log` | `hq-cli/src/commands/web.rs:925` | K |
| `~/.hq/run/host/session.json` | `hq-host/src/state.rs:112` | L |
| Desktop `logs/host.log` | `hq-desktop/src/desktop.rs:22` | K, when the path resolves (Open question 4) |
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
- `src/db.rs`, `src/files.rs`: the read-only schema walk and file walk (backup skip by archive header plus name).
- `src/locate.rs`, `src/locate_db.rs`: the list a person can act on.
- `src/erase.rs`: `erase_subject`. `src/report.rs`, `src/error.rs`. `src/request.rs` is planned with "delete everything".
- `src/export.rs` (PR 2) and `src/everything.rs` (PR 3).
- `tests/erase.rs`, `db_pass.rs`, `scan.rs`, `places.rs`, `boundary.rs`, plus `tests/common.rs` to build the fixture with real migrations through `Database::open`; `export.rs` and `everything.rs` are planned.
- `CLAUDE.md`, which states these rules:
  - never log or return text; the `Located` list stays in memory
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
  - `forget <cN>` (planned): runs `locate`, shows the list, asks for the customer's name to be typed on the terminal, then calls `erase_subject` with HQ stopped.
- `src/commands/data.rs` (new):
  - `export <dir>`
  - `erase-everything`, which asks for `ERASE_EVERYTHING_PHRASE`
  - `places`, which prints the table

  There is no `--yes` flag. `fn confirm(expected: &str, input: &mut dyn BufRead, is_tty: bool) -> anyhow::Result<()>` refuses when `!is_tty` or when `HQ_SESSION_ID` is set.
- `src/commands/start/mod.rs:23-27` (planned, with "delete everything"): before `Database::open`, call `hq_rights::carry_out_pending(&roots_from(config))?`. When no request file exists, this is one `stat` and nothing else, so stock HQ is unchanged.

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
    pub vault: PathBuf,
    pub database: Option<PathBuf>, // None ends an erase Incomplete
    pub hq_home: Option<PathBuf>,
    pub log_dirs: Vec<PathBuf>,
}

pub enum Outcome { Remaining, Incomplete }      // no "verified": HQ cannot prove a person is gone

pub struct EraseReport {                         // no Serialize; Debug prints counts
    pub changed_books: bool, pub rows_removed: usize, pub customers_removed: usize,
    pub books_unreadable_lines: usize, pub snapshots_swept: usize,
    pub published_workbooks: u64,                // counted, never deleted; 0 is not "none exist"
    pub scan: Option<ScanReport>, pub after: Option<Located>, pub outcome: Outcome,
}

pub fn scan(roots: &Roots, name: &str) -> Result<ScanReport, Error>;
pub fn locate(roots: &Roots, name: &str) -> Result<Located, Error>;      // in memory only
pub fn erase_subject(roots: &Roots, id: hq_books::CustomerId, typed_name: &str)
    -> Result<EraseReport, Error>;
// Planned: erase_everything, export_all, books_workbook, request / carry_out_pending
```

### `erase_subject` order (each step can be run again)

1. Look up the customer by the `id` and `name` columns only. If listed, the typed name must match it (trim, ASCII case-insensitive), else nothing changes; a name that cannot be read refuses. An id that never existed is refused. One that existed and is gone is read-only: it locates and reports, and ledger rows still naming it make the outcome `Incomplete`.
2. `locate`, then read the published workbook targets from the snapshots.
3. `hq_books::remove_customer`: temp files, snapshots, ledger rows, and the customer line last.
4. `scan` and `locate` again. After the books changed this never returns an error: a failed second look is `Incomplete` with `scan` or `after` empty.

`Remaining` is the normal result and not a failure. `Incomplete` when something could not be read or looked at, or no database root was given.

Published workbooks and backups are counted and never deleted.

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
| Backups are never touched by either erase, and a real one (by header) is counted. | `a_real_backup_is_remaining_and_a_lookalike_is_read` |

**Not defended.** A harness with an unsandboxed shell running as the owner's user can already delete the vault with `rm`. That is outside HQ's boundary and is said in `docs/data-rights/README.md`.

## 9. Confirmation flow (screen and CLI)

1. The owner picks a customer. A preview shows counts from `locate`: "This name appears in 3 chat threads, 1 memory, 2 notes ...", as counts only until they confirm.
2. Below it is what HQ does not do: it removes the customer records only, and everything else is listed for them to edit or delete. The first line also says "Older backups keep a copy until they are replaced." It says every published ledger workbook must be deleted or published again by hand.
3. A field asks the owner to type the customer's name. For everything (planned), they type the phrase.
4. "Delete the customer records" calls `erase_subject`. The result page shows the list from `Located`. `Remaining` is shown as the normal result, never as a failure, and never as "gone everywhere".

**The customer notice** (string `data_rights_notice`, with a copy button):

> "We keep your name and payments in our own books on our own device; ask us any time for a copy, or to delete them (older backups we keep are replaced over time)."

## 10. Risks

- **A short or common name** (for example "May") lists many unrelated places. `locate` matches whole words and counts hits inside longer words apart, and the name must be at least 3 characters.
- **The list is sensitive.** Paths contain the name. It stays in memory, has no `Serialize` and no revealing `Debug`, and is never written to disk.
- **One erase sweeps every customer's snapshots.** Each snapshot holds the whole ledger, so all must go. HQ then forgets all published workbooks; the owner deletes or republishes each by hand.
- **The look is not complete.** Compressed files, other letter case, renamed backups, BLOB values and places HQ does not see are not read. Known gaps are listed in `docs/techdebt/parked-rights-and-pack.md`.
- **WS5 drift.** If `Row` gains a field, `export_has_one_column_per_row_field` stops compiling, which is the intended signal. If `remove_customer` changes signature, PR 1 changes with it.

## 11. Open questions, with the default taken

1. **What are "originals" for books?** Nothing in B writes them today.
   - Default: the reserved folder `_data/books/originals/c<id>/`, which is removed whole.
   - Pictures attached in chat (`_media`) cannot be searched and are listed as not reached.
2. **Edit free text for the person?**
   - Decided: no. HQ never rewrites or deletes free text, notes, other database rows, files or logs. It lists them.
3. **Should "everything" include `~/.hq/config.yaml` and the keys?**
   - Default: no. HQ must still start. The screen says "Your settings and provider keys stay on this device."
4. **Desktop log path** (`hq-desktop/src/desktop.rs:22`): the base folder was not verified.
   - Default: include it in `log_files` when it exists, and verify it in PR 1.
5. **Erase without a service manager** (Docker, or a plain `hq start`).
   - Default: the web route answers 409 with a hint. The CLI carries out the request directly when HQ is not running.
6. **Who sees the page?**
   - Default: the settings entry appears only when `_data/books/customers.md` exists. The CLI commands are always present, and their help text is the only change stock HQ shows.

## 12. Not built

- Rewriting, redacting or deleting free text, notes, other database rows, files or logs. Everything but the customer records is listed for the person.
- Erasing from backups, update snapshots, sinks, paired machines, other browsers and phones, model providers, or chat apps. They are listed as not reached.
- Matching other spellings, phone numbers or faces in pictures, and OCR of originals.
- A model-facing tool or chat command for any of this, ever.
- Scheduled or automatic deletion and retention policies.
- Encrypting the vault at rest.
- Legal wording. The notice is plain words, not compliance advice.

## 13. PR split

1. **`feat(rights): erase a customer's records and list the rest`** (Lane A): crate core, places, `locate`, `erase_subject`, docs. `hq books forget` and the start hook follow with "delete everything".
2. **`feat(rights): export everything as files and a spreadsheet`** (Lane A): `export_all`, `books_workbook`, `hq data export`.
3. **`feat(rights): delete everything`** (Lane A): `erase_everything`, `hq data erase-everything`.
4. **`feat(web): owner-only data rights routes`** (Lane A).
5. **`feat(apps): Your data page on web and phone`** (Lane B): strings, page, wipe fixes, Android screen, the customer notice.
