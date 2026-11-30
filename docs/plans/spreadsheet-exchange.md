# WS7 plan: two way spreadsheet exchange, in three PRs

> Planning note written against `main` at `9bfef8ef`. Check every path and line before relying on it; nothing here is built unless the code says so.

Repo: `<repo>` (paths below are relative to it, read only while planning). `hq-books` is on branch `feat/hq-books`; its contract is the planning brief there. All `hq-books` symbols below were read in that worktree (`crates/hq-books/src/{model,store,note}.rs`) and may move; re-check before coding.

## Goal

A person edits a shared `.xlsx` in Excel, LibreOffice or Google Sheets, and HQ sees what changed without losing the person's formulas. HQ never silently edits confirmed history: a change to a confirmed row becomes a correction (a new row pointing at the old one, per `hq-books`).

## Design in one paragraph

HQ publishes a workbook: sheet 1 holds the rows, a hidden first column holds the row id, each column is marked HQ's or the person's, and a hidden sheet `_hq` holds a marker. HQ keeps a snapshot of what it published, taken by reading its own bytes back with the same reader used for read back (so formula text is compared like with like). Read back opens the returned file with hard caps, reads values and formula text, compares by row id against the snapshot and returns a short `Vec<Change>`. Nothing is applied by the reader. PR (c) adds a shared folder as the transport (publish and pull). Stock HQ is unchanged: no config key set means no new code path runs.

## Layers and ownership

| Piece | Where | Why there |
|-------|-------|-----------|
| Writer options (hidden id column, per column owner, protection, `_hq` marker) | `crates/suite/hq-suite-xlsx` (new `src/exchange.rs`) | The only native `.xlsx` writer (`lib.rs:93` `write_xlsx`, `package.rs:125` `workbook`, `:235` `sheet_xml`, `:268` `cell_xml`). Pure bytes in and out. |
| Formula aware, capped reader | `crates/hq-convert/src/ingest/sheet_formulas.rs` (new), `pub use` from `ingest/mod.rs` | calamine 0.38 is a dependency only of `hq-convert` (`Cargo.toml:27`); `Package` and `Limits` live there (`ingest/package.rs:17,42,50,76`). The existing `sheet.rs:37 read` drops formulas and is Markdown oriented, so it is left alone. |
| Snapshot, diff, `Change` | new crate `crates/suite/hq-suite-exchange` | Pure and testable; does not belong in the writer or the importer. Needs a row in `crates/suite/CLAUDE.md` Crates table and a workspace member (boundary test `hq-suite-adapter/tests/boundary.rs` checks both). |
| Books mapping, files, folder, CLI | `crates/suite/hq-suite-adapter/src/exchange.rs` (new), `crates/hq-cli/src/commands/suite.rs` | Only the adapter may read config, touch HQ, or add commands (`crates/suite/CLAUDE.md` rule 2). Paths come in via `SuitePaths` (`hq-suite-store/src/paths.rs:17`), rule 3. |

Suite rule check: `hq-suite-exchange` may depend on `hq-convert`, `hq-suite-xlsx`, `hq-suite-md`, `serde`, `serde_json`, `sha2`, `hex`, `thiserror`. It must not depend on `hq-books`, any `HOST_CRATES` entry (`boundary.rs:14`), do I/O, read env, read the clock (the clock comes in as a value), or open a socket. The adapter does all file work (`hq-suite-store::fsx::atomic_write` at `fsx.rs:61`, `write_new` at `:74`, `sha256_bytes` at `:151`).

## Shared types (crate `hq-suite-exchange`)

```rust
pub const MARKER_SHEET: &str = "_hq";          // hidden sheet
pub const MARKER_MAGIC: &str = "hq-exchange/1";

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Owner { Hq, Person }                    // who may change a column

pub struct ColumnSpec { pub header: String, pub ty: hq_suite_md::ColType, pub owner: Owner }

pub struct ExchangeSpec {
    pub sheet: String,                // visible sheet name, 1..=31 chars
    pub columns: Vec<ColumnSpec>,     // data columns; the id column is added by the writer
    pub rows: Vec<ExchangeRow>,       // id + cells as note text ("=..." is a formula)
}
pub struct ExchangeRow { pub id: String, pub cells: Vec<String> }

pub struct Marker { pub file_id: String, pub layout_sha256: String }  // file_id = 32 hex chars, caller supplies

pub struct Snapshot {                  // JSON, schema_version 1
    pub schema_version: u32, pub marker: Marker, pub columns: Vec<ColumnSpec>,
    pub rows: Vec<SnapRow>,            // in published order
}
pub struct SnapRow { pub id: String, pub cells: Vec<SnapCell> }
pub struct SnapCell { pub value: String, pub formula: Option<String> }  // formula without leading '='

pub enum Change {
    NewRow     { at_row: u32, cells: Vec<SnapCell> },             // blank id, some cell filled
    Edited     { id: String, col: usize, from: SnapCell, to: SnapCell, formula_unsure: bool },
    HqColumnTouched { id: String, col: usize, from: SnapCell, to: SnapCell },
    Removed    { id: String },                                    // row gone or id cleared; never applied
    Duplicate  { id: String, at_rows: Vec<u32> },                 // copied row; blocks apply
    UnknownId  { at_row: u32, id: String },
}

pub enum ReadError {              // plain wording in Display, English first, via the string table
    NotXlsx, Macros, ExternalLinks, EmbeddedObjects, TooLarge, TooManyRows, TooManyColumns,
    Malformed, NotOurs /* no valid marker */, WrongFile /* marker file_id differs */,
    LayoutChanged /* header or owners differ from snapshot */,
}
```

Functions:

```rust
// hq-suite-xlsx/src/exchange.rs
pub fn write_exchange(spec: &ExchangeSpec, marker: &Marker) -> Result<(Vec<u8>, XlsxReport), XlsxError>;

// hq-convert/src/ingest/sheet_formulas.rs
pub struct FormulaSheet { pub name: String, pub top: u32, pub left: u32, pub cells: Vec<FormulaCell> }
pub struct FormulaCell { pub row: u32, pub col: u32, pub value: String, pub formula: Option<String>, pub shared: bool }
pub fn read_formulas(bytes: &[u8], limits: &Limits, caps: &FormulaCaps)
    -> Result<Vec<FormulaSheet>, ConvertError>;   // xlsx only; includes hidden sheets (marker is hidden)
pub struct FormulaCaps { pub max_rows: u32, pub max_cols: u32, pub max_cells: usize }

// hq-suite-exchange
pub fn exchange_limits() -> hq_convert::ingest::Limits;      // 16 MiB input, 200 entries, 32 MiB per part, 96 MiB total, 2_000_000 xml nodes
pub fn snapshot_of(published: &[u8]) -> Result<Snapshot, ReadError>;   // reads our own bytes with the read back reader
pub fn read_back(bytes: &[u8], snap: &Snapshot) -> Result<Vec<Change>, ReadError>;
pub fn recognise(existing: &[u8], file_id: &str) -> Result<(), ReadError>; // for the publish guard
pub fn normalise_formula(f: &str) -> String;
```

## PR (a): publish a workbook

Done when (named tests):

1. `hq-suite-xlsx/src/tests.rs` (or new `tests/exchange.rs`): `publish_writes_hidden_id_column`, `publish_marks_hq_columns_protected_and_person_columns_unlocked`, `publish_writes_marker_sheet_hidden`, `publish_stock_write_xlsx_is_byte_identical` (existing `write_xlsx` output unchanged for the same input; golden bytes taken before the edit).
2. `hq-suite-exchange/tests/publish.rs`: `snapshot_equals_what_was_written` (write, `snapshot_of`, cell by cell equal to the spec incl. formulas), `snapshot_is_stable_across_two_publishes_of_same_rows`, `layout_hash_changes_when_a_header_or_owner_changes`.
3. `hq-suite-adapter/tests/exchange_publish.rs` (uses `hq-books` as dev-dep, already added by WS5 for `books_ledger.rs`): `books_ledger_publishes_with_row_ids`, `publish_refuses_to_overwrite_unknown_file`, `publish_overwrites_own_previous_file`, `publish_refuses_file_with_other_file_id`, `snapshot_written_under_data_books_exchange_with_private_mode`.

Writer changes (`hq-suite-xlsx`):
- `exchange.rs`: build `Vec<SheetSpec>`-like internal rows with a leading id column and reuse `cells::build` (`cells.rs:44` region, `Built`/`BuiltSheet` at `:34-48`). Do not fork cell logic: add to `BuiltSheet` an optional `ExchangeLayout { hidden_cols: Vec<u32>, locked_cols: Vec<u32> }` (default empty), and to `sheet_xml` (`package.rs:235`) emit `<col ... hidden="1"/>` for hidden columns, `<sheetProtection sheet="1" formatColumns="0" formatRows="0" insertRows="0" deleteRows="0" sort="0" autoFilter="0"/>` and cell styles with `<protection locked="0"/>` for person columns. No password: protection is advisory and exists to stop accidental edits, not to secure anything (stated in docs and the plan's risk list).
- Marker sheet: second `<sheet state="hidden" name="_hq">` in `workbook` (`package.rs:125`), cells A1 magic, A2 file id, A3 layout sha256. Use `state="hidden"`, not `veryHidden` (Google Sheets and LibreOffice round trip plain hidden more reliably; see open question 2).
- Ids are written as inlineStr text (`cell_xml`, `package.rs:268`) so Excel keeps them as text; the id column header is `_id` and the column width 0 plus hidden.
- All HQ text cells that begin with `=` stay a formula only when the row spec says so (`ExchangeRow` cells follow the same `=` rule as notes, through the existing `formula_is_safe`, `cells.rs:167`). Text that begins with `+ - @ \t \r` and came from data (not typed as a formula by the owner) is written as inlineStr, which spreadsheets do not execute. No new escaping is added to the xlsx cell text; CSV export is out of scope.

Adapter changes (`hq-suite-adapter/src/exchange.rs`, `lib.rs` module line):
- `pub fn books_spec(rows: &[hq_books::Row], customers: &[hq_books::Customer], currency: &Currency) -> ExchangeSpec`. Column owners: `id, status, kind, source, review, against, corrects` are `Hq`; `customer, date, amount, note` are `Person` (default; open question 1). Amount shown in major units text via the same money formatting hq-books uses in its note (reuse its public formatter if exposed; else format `i64` minor units with the currency exponent in a 10 line helper, checked arithmetic).
- `pub fn publish(paths: &SuitePaths, books: &Books, target: &Path, now_hex_id: impl FnOnce() -> String) -> Result<PublishReport>`:
  1. Read `target` if it exists (size cap 16 MiB; larger means refuse). Present and not recognised (`recognise` fails) means `Err(NotOurs)`, nothing written. Present and marker `file_id` differs from the stored snapshot's `file_id` means `Err(WrongFile)`. Absent means new file id.
  2. Build bytes, `snapshot_of(&bytes)`, write snapshot first (`atomic_write` to `_data/books/exchange/<file_id>.snap.json`, mode 0600 through the same helper hq-books uses; adapter owns this because the snapshot holds names), then write the workbook with `atomic_write`. Crash between the two leaves a snapshot with no newer workbook: harmless, the next publish overwrites it.
  3. Single in-process lock around the whole step (a `static Mutex<()>`, as `hq-books` `WRITE_LOCK`, `store.rs:94`).

PR (a) is useful alone: the owner gets a workbook out of HQ.

## PR (b): read back

Done when (named tests):

`hq-convert/tests/sheet_formulas.rs`:
- `reads_plain_formula_text_and_cached_value`
- `shared_formula_followers_are_expanded` and `shared_cells_are_flagged_shared` (use `next_cell_with_formula_metadata` per S1 recommendation, `.brief/s1-findings.md` "Recommendation")
- `orphan_shared_follower_is_not_a_formula_and_is_flagged` (S1: orphan yields empty, silently dropped)
- `huge_dimension_with_one_cell_is_fast_and_sparse` (S1 `huge_dimension.xlsx`)
- `absolute_position_is_start_plus_offset` (S1: `Range::start()` is the first non empty formula cell)
- `ods_and_xls_are_refused`

`hq-suite-exchange/tests/read_back.rs`, one per bullet:
- `unchanged_file_gives_no_changes`
- `person_column_edit_gives_edited`
- `hq_column_edit_gives_hq_column_touched_not_edited`
- `new_row_without_id_gives_new_row`
- `deleted_row_gives_removed`, `cleared_id_gives_removed_and_new_row`
- `copied_row_gives_duplicate_and_blocks_apply`
- `unknown_id_gives_unknown_id`
- `row_order_changed_by_sort_is_no_change` (compare by id, not position)
- `formula_kept_when_person_types_formula_over_value` (to.formula is `Some`)
- `formula_text_equal_after_normalising_xlfn_case_and_spaces`
- `quoted_sheet_or_structured_ref_in_shared_formula_gives_formula_unsure_not_edited` (S1 BUG 1 and 2)
- `file_without_marker_is_refused_not_ours`, `marker_with_other_file_id_is_refused`, `header_renamed_is_layout_changed`, `column_inserted_is_layout_changed`
- Hostile, each expecting a plain `ReadError` or a reduced result, never a panic: `zip_bomb_refused` (many MB of zeros in one part, ratio beyond `Limits`), `too_many_entries_refused`, `macro_workbook_refused` (`xl/vbaProject.bin` or macroEnabled content type), `external_links_refused` (`xl/externalLinks/` part or `[n]` in a formula), `embedded_ole_or_activex_refused`, `huge_sheet_too_many_rows_refused` (more than 20_000 rows with data), `too_many_columns_refused` (more than 100, matching `sheet.rs:22 MAX_COLUMNS`), `truncated_xml_is_malformed` (S1: `XmlEof`), `not_a_zip_refused`, `hidden_huge_dimension_with_few_cells_ok`.
- Injection: `person_text_starting_with_equals_plus_minus_at_is_kept_as_text_value` (never promoted to formula), `unsafe_formula_is_flagged_and_never_applied` (HYPERLINK, WEBSERVICE, `[1]Sheet1!A1`, DDE pipe, over 8192 chars, using `hq_suite_xlsx::formula_is_safe`, re-exported at `lib.rs:20`; the `Change::Edited.to` has `formula: None` and `unsafe_formula: true` when it fails; add that bool field to `SnapCell`'s changed variant `Edited`).
- Round trips from real programs: `roundtrip_libreoffice_xlsx` (new `hq-suite-exchange/tests/libreoffice.rs`, copies the pattern of `hq-suite-xlsx/tests/libreoffice.rs`; skips with a printed note when `soffice` is absent; converts the published file xlsx to xlsx with `soffice --headless --convert-to xlsx`, then `read_back` expects zero changes, then a scripted edit expects one `Edited`). `roundtrip_excel_shaped` and `roundtrip_gsheets_shaped`: synthetic files hand built in the test to mimic what those programs write (shared strings instead of inlineStr, styles renumbered, `_xlfn.` prefixes, shared formulas, dropped `<sheetProtection>`, columns merged into `<cols min max>` spans, `definedNames`, `docProps` app names). These are labelled synthetic in the test names and module doc. `roundtrip_real_files_dir` is `#[ignore]` and reads `HQ_EXCHANGE_REAL_DIR` (a test only variable; tests may read env, the rule binds `src/`): each `*.xlsx` there that has a sibling `*.expect.json` must pass. Real files never enter the repo (`crates/suite/CLAUDE.md` "Working here"). The owner must supply Excel and Google Sheets exports for this test (open question 3); LibreOffice real round trip runs without them.

Reader design (`sheet_formulas.rs`):
- Open with `Package::open` and `check_sizes` (`package.rs:50,76`) using `exchange_limits()`; refuse by scanning `pkg.names()` for `xl/vbaProject.bin`, `xl/externalLinks/`, `xl/embeddings/`, `xl/activeX/`, `xl/connections.xml`, `customUI`, and content type containing `macroEnabled`. Reuse the scan style of `xlsx_features.rs:14 scan`. Run these checks before calamine sees the bytes.
- Sniff by magic and `sniff` (`ingest/sniff.rs`): only `Kind::Xlsx`; ods and xls give `NotXlsx` with the plain line "Save the file as .xlsx and try again". Reason: S1 addendum (ods text is OpenFormula, xls formulas unusable).
- Use `open_workbook_auto_from_rs` as `sheet.rs:68` does, then for each sheet (hidden included) `worksheet_range` and `worksheet_formula`. Enforce `FormulaCaps` from `range.get_size()` before iterating cells; a dimension larger than caps with few cells is fine (sparse read, S1 `huge_dimension`), more than `max_cells` non empty cells is `TooLarge`. Defaults: `max_rows` 20_000, `max_cols` 100, `max_cells` 500_000.
- Shared cell detection through `next_cell_with_formula_metadata` so `shared: true` cells compare by normalised text, and when the formula contains `'` or `[` the comparison result is `formula_unsure`.
- The reader returns text only; it never evaluates and never follows a reference.

Diff (`hq-suite-exchange/src/diff.rs`): index file rows by id column; locate the id column by the hidden first column header `_id` (error `LayoutChanged` otherwise); compare to `snap.rows` by id; for each data column compare `value` and `normalise_formula(formula)`; owner `Hq` column differences produce `HqColumnTouched`. Sort changes by row. Cap the returned list at 1_000 changes and add a final `Change` count line via `ReadSummary { changes, truncated: bool }` (return type is `(Vec<Change>, bool)`).

Books apply (adapter, `exchange.rs`):
```rust
pub struct ApplyPlan { pub new_drafts: Vec<hq_books::NewRow>, pub corrections: Vec<hq_books::NewRow>, pub draft_edits: Vec<DraftEdit>, pub held: Vec<Change> }
pub fn plan_apply(rows: &[hq_books::Row], changes: &[Change]) -> ApplyPlan;
pub fn apply(books: &hq_books::Books, plan: &ApplyPlan) -> Result<usize>;
```
- `Edited` to a column in `{amount, date}` on a row whose `status` is Confirmed becomes a correction: a new `NewRow` with `corrects: Some(id)`, `status: Draft`, `source: "exchange"`, and for amount the signed difference in minor units computed with checked arithmetic (`i64::checked_sub`); a date change is a correction with amount 0 only if hq-books supports it, else held (open question 4). The correction is a draft; the owner confirms it through the existing review path.
- `Edited` on a Draft row: held in `held` unless hq-books gains an edit-draft call (open question 4 default: held, shown to the owner; no draft editing API is added in this workstream).
- `NewRow` becomes a draft `NewRow` with `source: "exchange"`; every unparsable cell holds the whole row (`held`) with a reason; never guess a customer.
- `Removed`, `HqColumnTouched`, `UnknownId`, `Duplicate` are never applied. They are listed to the owner.
- All of `hq_books::Books::add_rows` (`store.rs:223`) is used; confirmed rows are never edited (the crate forbids it). Tests in `hq-suite-adapter/tests/exchange_apply.rs`: `confirmed_amount_edit_becomes_signed_correction_draft`, `correction_does_not_change_totals_until_confirmed`, `new_row_becomes_draft`, `draft_edit_is_held_not_applied`, `removed_row_is_not_deleted`, `hq_column_edit_is_ignored_and_reported`, `amount_overflow_is_refused`, `formula_in_person_cell_never_reaches_the_note_as_formula_for_amount_column` (an amount cell with a formula uses its cached value; no formula text is written into the note), `text_with_pipes_newlines_and_leading_equals_is_escaped_by_books_not_here` (asserts the note stays one table row), `read_back_twice_does_not_duplicate_new_rows` (idempotence: after apply the adapter re-publishes and replaces the snapshot, see below).

State after apply: the adapter rewrites the snapshot only when `publish` runs again. A second read of the same unchanged returned file would repeat the same changes, so `pull` records `last_applied_sha256` of the returned file in the snapshot sidecar (`<file_id>.state.json`) and skips an identical file; the test is `same_file_pulled_twice_applies_once`.

CLI (`crates/hq-cli/src/commands/suite.rs`, `SuiteCommand` enum at `:11`): `hq suite exchange publish <path>`, `hq suite exchange read <path>` (prints the change list, applies nothing), `hq suite exchange apply <path> --yes`. Off unless used; no config.

## PR (c): shared folder transport

Done when (`hq-suite-adapter/tests/exchange_folder.rs`):
- `publish_to_folder_writes_one_file_per_book`
- `pull_ignores_partial_and_lock_files` (`~$name.xlsx`, `.~lock.name.xlsx#`, `*.tmp`, `*.part`, names containing `conflicted copy` or `(1)` second copies; they are listed as "skipped" and never read)
- `pull_waits_until_file_is_stable` (size and mtime equal across two observations, the observation time passed in as a value; one poll is not enough)
- `pull_reads_only_the_file_with_our_marker`
- `folder_symlink_and_path_escape_refused` (a symlink leaving the folder, `..` in a name)
- `file_larger_than_cap_is_not_read`
- `no_config_key_means_no_folder_code_runs` (stock unchanged)
- `publish_never_overwrites_a_newer_unreturned_edit`: when the file on disk differs from the last published sha256 and has not been pulled, publish refuses with "The file in the folder has changes HQ has not read. Read them first."

Changes:
- `crates/hq-core/src/config/suite.rs:9` `SuiteConfig`: add `#[serde(default)] pub exchange: ExchangeConfig` with `folder: Option<String>` (absolute path) and `auto_pull: bool` (default false). Default struct equals current behaviour; a test asserts `SuiteConfig::default()` serialises unchanged apart from the new key being absent or null (check how existing tests do this and match).
- Adapter `exchange_folder.rs`: `pub fn publish_to_folder`, `pub fn pull_folder(paths, books, folder, now) -> Result<PullReport>`; all folder reads through one function that opens a file with `O_NOFOLLOW` semantics (reject `symlink_metadata().is_symlink()`), checks size before reading, and rejects names not ending `.xlsx` case insensitively. HQ writes only inside the folder it was given, with `atomic_write`, and never deletes, renames or touches a file it did not recognise.
- Optional daemon tick `suite-exchange-pull` (adapter, same pattern as the dashboard refresh task) only when `auto_pull` is true: it reads, builds a change list, and stores it for the owner; it never applies without the owner. Off by default. If the daemon wiring costs more than one small file, drop it and ship only the CLI (open question 5).
- Rule 4 holds: the folder is a path; any sync (Syncthing, Drive, a USB stick) is outside HQ. No network code.

## Exact files to change

| File | Change | PR |
|------|--------|----|
| `crates/suite/hq-suite-xlsx/src/exchange.rs` (new), `lib.rs:11-20` (`mod exchange; pub use`), `package.rs:125,235,268`, `cells.rs:34-48` (optional layout field) | writer | a |
| `crates/suite/hq-suite-xlsx/tests/exchange.rs` (new) | tests | a |
| `crates/suite/hq-suite-exchange/{Cargo.toml,src/lib.rs,src/snapshot.rs,src/diff.rs,src/marker.rs,src/error.rs}` (new), root `Cargo.toml` members and `[workspace.dependencies]` | crate | a, b |
| `crates/suite/CLAUDE.md` Crates table | one row | a |
| `crates/suite/hq-suite-adapter/tests/boundary.rs` | only if its crate list constant names suite crates explicitly (grep `hq-suite-xlsx` found none in that file, so likely no change; confirm it passes) | a |
| `crates/hq-convert/src/ingest/sheet_formulas.rs` (new), `ingest/mod.rs:24` (`pub mod sheet_formulas;` near `mod sheet;`, and a `pub use`) | reader | b |
| `crates/hq-convert/CLAUDE.md` entry points table | one line | b |
| `crates/suite/hq-suite-adapter/src/exchange.rs` (new), `lib.rs` (module), `Cargo.toml:18-36` add `hq-suite-exchange` and promote `hq-books` from dev-dep to dependency in (b) | glue | a, b |
| `crates/hq-cli/src/commands/suite.rs:11` | subcommand | a, b |
| `crates/hq-core/src/config/suite.rs:9` | `exchange` config | c |
| `crates/suite/hq-suite-adapter/src/exchange_folder.rs` (new) | folder | c |
| `docs/suite/EXCHANGE.md` (new), root `CLAUDE.md` row, changelog fragment per PR | docs | a, b, c |

Not touched: `crates/suite/hq-suite-adapter/src/{sheet_ops,ref_shift,edit}.rs`. They edit notes and shift references when rows move inside HQ; the exchange works on files and by row id, so it does not need them. `ref_shift.rs:433 shift_formula` is the one candidate reuse (when HQ inserts rows in the ledger between publish and read back, formulas the person wrote in their columns would refer to old positions); left out and recorded under "not built".

## Lanes

- Rust lane A (suite): `hq-suite-xlsx`, `hq-suite-exchange`, adapter `exchange*.rs`, CLI.
- Rust lane B (convert): `hq-convert/src/ingest/sheet_formulas.rs` and its tests. Independent of A until PR (b); A's reader calls B's `read_formulas`, so B merges first inside PR (b).
- Config lane: `hq-core` config (PR c only; one small edit).
- Web or Android: none. No new REST route, no device action, no UI. If a later UI wants it, it goes through the adapter.

## Build footprint

Compile and test only: `-p hq-suite-xlsx`, `-p hq-suite-exchange`, `-p hq-convert` (reader tests via `--test sheet_formulas`), `-p hq-suite-adapter` (incl. `--test boundary`, `--test exchange_publish`, `--test exchange_apply`, `--test exchange_folder`), `-p hq-books` (read only dependency), `-p hq-core` (PR c), `-p hq-cli` (check only). No full workspace build. `hq-convert` is large, so run the reader tests as `cargo nextest run -p hq-convert --test sheet_formulas`. Adding `hq-suite-exchange` as an adapter dependency must not make `hq-core`, `hq-db`, `hq-tool-api` or `hq-tools` rebuild (the layering test at `boundary.rs:220` guards that; `hq-core` gains only a config struct and no suite dependency).

## Security and privacy boundaries (each is a test above or below)

- No network: `hq-suite-exchange` and `hq-suite-xlsx` manifests and sources pass `boundary.rs` (extraction rules 1-4). Test: `boundary` plus new `exchange_crate_has_no_host_or_network_dependency`.
- Names stay local: snapshot and state files only under `_data/books/exchange/`, mode 0600; `exchange_publish::snapshot_written_under_data_books_exchange_with_private_mode`. No file name, path or customer name in any log line or error (tests: `errors_carry_no_paths_or_names`).
- Never overwrite what it does not recognise: `publish_refuses_to_overwrite_unknown_file`, `publish_refuses_file_with_other_file_id`, and a zero byte or directory at the target is also refused.
- Hostile inputs: all listed in PR (b); each returns a plain `ReadError` or a reduced result within time. Add a `deadline` test: the hostile suite runs in under 10 seconds total (assert on elapsed, loose).
- Formula safety: person formulas are data. They are read as text, flagged unsafe by `formula_is_safe` (`cells.rs:167`), never evaluated by HQ and never written into a note as a formula by the exchange.
- Confirmed rows are never edited (`hq-books`), tested in `exchange_apply`.
- Protection is advisory; do not describe it as security. `HqColumnTouched` is how HQ copes when it is bypassed.

## Risks

1. Formula text from real Excel and Google Sheets is unverified (S1 "Not verified"). Mitigation: same reader on both sides, normalisation, `formula_unsure` for the known two shared-formula bugs, the real files test. Upstream the two calamine bugs separately (not in this workstream).
2. Excel may drop or rename the hidden `_hq` sheet or the hidden column on save, or the person may delete the sheet. Result is a refusal (`NotOurs` or `LayoutChanged`), never a guess. HQ prints how to restore: publish again, copy the new rows over.
3. Google Sheets and Excel can turn ids like `r12` into text with a leading apostrophe or convert them; inlineStr plus the `r` prefix makes a number conversion unlikely. Test `id_survives_roundtrip_as_text`.
4. calamine memory on dense sheets inside the caps (500_000 cells) is bounded; measure once on a dense synthetic file and record it in `docs/suite/EXCHANGE.md` (no cargo build disk issue beyond the targeted crates).
5. Two writers: a person saves while HQ publishes. The folder step refuses to overwrite an unread edit (PR c); within one device the lock serialises.
6. `hq-books` is in flight (`unsure` field being added). The adapter mapping is the only place that names it, so API drift costs one file.
7. Locale: Excel in some locales stores formulas with the same English function names inside the file (the file format is locale independent), so no translation is needed; decimal comma in displayed values is not in the file. Test `locale_independent_numbers`.

## Open questions and the default taken

1. Which columns are the person's? Default: `customer, date, amount, note` are the person's; the rest are HQ's. Set in one function `books_spec`.
2. Hidden or very hidden marker sheet? Default: `hidden`. Switch only if a real file shows a program un-hiding it.
3. Real Excel and Google Sheets files: the owner must supply them (outside the repo). Default: PR (b) ships with synthetic and real LibreOffice round trips and the gated test; the done criterion for those two programs stays open until files exist.
4. Edits to a confirmed row's date, and edits to a draft row: no draft edit API and no date correction exist in `hq-books` today. Default: held and shown, not applied. A follow up asks hq-books for them; not done here.
5. Daemon auto pull: default off and optional; drop if it costs more than one small file.
6. File name rule in the folder: `<ledger name>.xlsx`, one file per book. Default taken; no templating.
7. ods or xls input: refused with a plain instruction (S1 addendum). No conversion through LibreOffice in this workstream.

## Explicitly not built

- A patch writer that preserves everything the person added (charts, pictures, other sheets, styles). A publish replaces the file; a person's extra sheets are lost on republish, so the publish guard refuses to overwrite a file whose person content HQ has not pulled.
- Live co editing, merge of simultaneous edits, three way merge.
- Reading ods, xls, xlsm, or csv for read back.
- Evaluating the person's formulas, translating formulas between dialects, resolving defined names or external links.
- Draft editing, date correction, review lists, or data rights in `hq-books`.
- Any network transport, any cloud API, any chat tool or agent entry point for the exchange (the agent never reads the returned file).
- Use of `ref_shift` for formulas after row moves.
- Password protection of sheets.
