# WS8 plan: daily review list for drafts

> Planning note written against `main` at `9bfef8ef`. Check every path and line before relying on it; nothing here is built unless the code says so.

Written while `crates/hq-books` was still being built on `feat/hq-books`, so anything about `Books`, `Removal` and the write lock is marked "verify on landing".

## 1. Goal

A person opens one list of draft ledger rows at a time they chose, sees anything flagged unsure first, confirms all the clear ones in one tap, and looks at each unsure one on its own. Confirmed rows are locked. A later change is a new correction row. No model, helper or MCP caller can confirm anything.

## 2. Done when, as named tests

Rust, in `crates/hq-books/tests/review.rs` unless stated:

| Test | Proves |
|------|--------|
| `bulk_confirm_never_confirms_a_flagged_draft` | Seeded loop, 500 rounds: random drafts, random unsure flags, random id sets (including every flagged id, unknown ids, duplicates). After `confirm_bulk`, every row that was flagged is still `Draft`, and the set of newly confirmed ids is a subset of (requested AND draft AND clear). |
| `bulk_confirm_reports_every_skip_with_a_reason` | Flagged, unknown, already-confirmed and duplicate ids come back in `skipped` with `Skip::Unsure / Unknown / AlreadyConfirmed`; nothing is silently dropped. |
| `bulk_confirm_is_all_or_nothing` | If the final row set fails `rules::validate`, `Err` is returned and the note bytes on disk are unchanged. |
| `bulk_confirm_orders_a_correction_after_its_target` | A draft original and its draft correction in one request confirm together; a correction whose target stays a draft is skipped as `TargetNotConfirmed`, never written (matches `Error::UnconfirmedTarget`, `error.rs:32`). |
| `a_confirmed_row_is_locked` | `edit_draft` on a confirmed row returns `Error::Locked(id)` for every field; bytes on disk unchanged. Also: `unflag` and `flag` on a confirmed row return `Error::Locked`. |
| `a_later_change_is_a_correction_row` | Fixing a confirmed row goes through the existing `NewRow { corrects: Some(id) }` path; the original row text is byte identical afterwards. |
| `a_row_cannot_leave_confirmed` | No function in `review` or `store` takes a row from `Confirmed` back to `Draft` (compile-level: there is no such function; the test lists the public fns of the module by reading `lib.rs` re-exports and fails if a name matching `unconfirm\|revert\|redraft` appears). |
| `list_has_zero_rows` / `list_has_one_row` / `list_has_fifty_rows` | `review::list` returns empty / one / fifty in the documented order, with counts that add up; fifty is 7 unsure + 43 clear; unsure first, then oldest date, then id. |
| `list_never_prints_a_name_in_debug` | `format!("{:?}", list)` contains no customer name (same rule as `Customer` Debug, `model.rs:147`). |
| `confirm_one_confirms_a_flagged_draft_only_by_exact_id` | The single path works on an unsure draft, one id at a time, and clears nothing else. |

Web, in `crates/hq-web/src/books_review_api.rs` tests:

| Test | Proves |
|------|--------|
| `the_review_routes_need_the_owner_sign_in` | Without a session, or with an MCP key, the list and both confirm routes answer 401/403 (same guard as `/api/finance/import`, `finance_api.rs:1-6`). |
| `no_tool_or_mcp_route_reaches_the_owner_only_books_review` | Copy of `memory_api.rs:535-560`: scan `hq-tools/src`, `hq-mcp/src`, `hq-agent/src` and fail if any file contains `api/books/review`, `hq_books::review`, `confirm_bulk` or `confirm_one`. |
| `lite_does_not_serve_the_review_routes` | `profile_gate::lite_allows("/api/books/review")` is false (pattern: `memory_api.rs:527`). |
| `bulk_route_drops_flagged_ids_even_if_the_client_sends_them` | HTTP level repeat of the first Rust test through `POST /api/books/review/confirm`. |
| `bulk_route_refuses_more_than_500_ids` | 413 / `too_many_ids`, nothing written. |
| `a_confirm_body_cannot_carry_status_or_amount` | Unknown JSON fields are refused (`deny_unknown_fields`), so a client cannot smuggle an edit through confirm. |

Daemon, in `crates/hq-cli/.../tasks_periodic/books_review.rs` tests:

| Test | Proves |
|------|--------|
| `nothing_is_emitted_when_review_at_is_unset` | Default config: no item, no file read. Stock HQ unchanged. |
| `one_item_per_day_after_the_chosen_time` | Before `review_at` none; after it one; a second pass the same local day none (dedup key `books-review-YYYY-MM-DD`, `any_with_dedup`, `value_items.rs:529`). |
| `no_item_for_zero_drafts` | Zero drafts, no item. |
| `the_item_carries_counts_only` | Title and body contain digits and fixed words only; fails on any name or amount from the test ledger. |
| `the_source_is_device_only` | `BOOKS_REVIEW_SOURCE` is in `DEVICE_ONLY_SOURCES` (`value_bus.rs:141`), so web push skips it. |

Android (lane 3): `ReviewWordsTest`, `ReviewRulesTest` (see section 7).

## 3. Design in one paragraph

Add a small `review` module to `hq-books` that owns the only two functions that set a row to `Confirmed`: `confirm_bulk(ids)` which refuses flagged rows by construction, and `confirm_one(id)` for one reviewed row. Add one field to the row, `unsure: bool`. The web server exposes three owner-only routes (list, bulk confirm, confirm one). A daemon task emits one device-only inbox item per day at `books.review_at` whose link opens the list. The phone and the web app each get one screen. Confirm is never a tool: no HQ tool, MCP call or agent code names these functions or routes, and a test fails if one does.

## 4. Rust lane: files and exact changes

### 4.1 `crates/hq-books` (owned by the WS5 branch; WS8 must start from `feat/hq-books` after it has `store.rs`)

Verify on landing: `Books` API names, the lock type, how `Row` is parsed in `note.rs`. If a name differs, keep the signatures below and adapt the bodies.

1. `src/model.rs`
   - `Row` (line 94) and `NewRow` (line 112): add `pub unsure: bool`. Default false. Only a model-made or parser-made draft sets it; a confirmed row must have it false (enforced in `rules::validate`, new error `Error::UnsureConfirmed(RowId)`).
   - New `enum Skip { Unsure, Unknown, AlreadyConfirmed, Duplicate, TargetNotConfirmed }` (derive Debug, Clone, Copy, PartialEq, Eq).
2. `src/error.rs`: add `Locked(RowId)` ("row r12 is confirmed and cannot be edited"), `TooMany`, `UnsureConfirmed(RowId)`. Display text carries ids only, like the others.
3. `src/rules.rs` (`validate`, line 18): reject a `Confirmed` row with `unsure == true`. Add the invariant to the property test.
4. `src/note.rs` (not yet written): one extra table column `review` with values `ok` or `unsure`, written and parsed through `cell.rs`. Missing column in an older note reads as `ok`. Anything else is `Error::BadNote`, never a guess. The Suite tile "to review" counts `status=draft`; add a second tile `status=draft and review=unsure` so the Suite, not Rust, shows the unsure count (WS5 rule: do not compute display totals in Rust).
5. `src/store.rs`: add under the single write lock, atomic replace, private mode already used by `Books`:
   - `pub fn edit_draft(&self, id: RowId, patch: DraftPatch) -> Result<Row, Error>`. `DraftPatch { date: Option<NaiveDate>, amount: Option<i64>, customer: Option<CustomerId>, against: Option<Option<RowId>>, unsure: Option<bool> }`. A confirmed row returns `Error::Locked(id)`. Revalidates the whole set.
6. New `src/review.rs`, re-exported as `pub mod review;` in `lib.rs`:
   ```rust
   pub const MAX_BULK: usize = 500;

   /// One draft as the review list shows it. Holds a customer name: never log it.
   pub struct DraftView {
       pub id: RowId, pub kind: Kind, pub customer: CustomerId, pub customer_name: String,
       pub date: NaiveDate, pub amount: i64, pub against: Option<RowId>,
       pub corrects: Option<RowId>, pub unsure: bool, pub source: String,
   }                      // manual Debug impl: customer_name printed as "<redacted>"

   pub struct ReviewList { pub unsure: Vec<DraftView>, pub clear: Vec<DraftView> }
   impl ReviewList { pub fn total(&self) -> usize; pub fn is_empty(&self) -> bool; }

   pub struct Confirmed { pub confirmed: Vec<RowId>, pub skipped: Vec<(RowId, Skip)> }

   impl Books {
       /// Drafts only. `unsure` first, each group oldest date first, then id.
       pub fn review_list(&self) -> Result<ReviewList, Error>;
       /// Confirms the listed drafts that are clear. Flagged, unknown, confirmed and repeated ids
       /// are skipped and reported. One lock, one validation of the final set, one atomic write.
       pub fn confirm_bulk(&self, ids: &[RowId]) -> Result<Confirmed, Error>;
       /// Confirms exactly one draft, flagged or not, because a person is looking at it.
       pub fn confirm_one(&self, id: RowId) -> Result<RowId, Error>;
   }
   ```
   Rules inside `confirm_bulk`: `ids.len() > MAX_BULK` returns `Error::TooMany` before any read. Process ids in ascending order (a correction always has a higher id than its target because ids are never reused, so targets confirm first). The unsure check reads the row from disk under the lock, never from the caller. `confirm_bulk` has no parameter that can name an unsure row as allowed. Flag cleared nowhere in confirm: a confirmed row never carries `unsure`, and `confirm_one` is the only path allowed on a flagged row.
   - `DraftView` counts a draft correction as a draft row too (it never changes totals, per WS5).
7. Do not add `Books::unconfirm`. Do not add anything to `hq-books` that takes a caller identity: callers are trusted by who can reach them (section 6).

### 4.2 `crates/hq-core`
- New `src/config/books.rs`:
  ```rust
  #[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
  pub struct BooksConfig {
      /// Local `HH:MM` at which the daily review item appears. Unset (the default) means never.
      #[serde(default)] pub review_at: Option<String>,
  }
  impl BooksConfig { pub fn review_time(&self) -> Option<chrono::NaiveTime> } // None if unset or malformed
  ```
  Malformed text means off, with a warning in `hq doctor`; never a guess.
- `src/config/mod.rs`: `mod books;` beside `mod inbox;` (line 16), `pub use books::BooksConfig;` beside line 67, field `pub books: BooksConfig` with `#[serde(default)]` after `inbox` (line 307), `books: BooksConfig::default()` beside line 557.
- `src/types/value_bus.rs`: `pub const BOOKS_REVIEW_SOURCE: &str = "books_review";` beside line 137 and add it to `DEVICE_ONLY_SOURCES` (line 141). Names and amounts never go through a push service; the item has counts only anyway.

### 4.3 `crates/hq-cli` (daemon)
- New `crates/hq-cli/src/commands/start/daemon/tasks_periodic/books_review.rs`, modelled on `finance_nudge.rs`:
  `pub async fn run_books_review(db: &Database, config: &HqConfig, vault: &Path) -> Result<()>`.
  Steps: return at once if `config.books.review_time()` is `None`; read the owner zone with `hq_db::owner_prefs::timezone(db)` (fall back to UTC); if local time is before `review_at` return; if `hq_db::value_items::any_with_dedup(db, key)` return; open the ledger read only, call `review_list` counts; zero drafts, return; emit `ValueItem::new(BOOKS_REVIEW_SOURCE, ValueKind::Fyi, "N drafts to review (M unsure)", body)` with `.with_dedup_key(format!("books-review-{date}"))` and `link = Some("/books/review")`. Body is a fixed sentence plus the two counts.
  The ledger is opened without ever constructing a model, agent or tool. Pure counts leave the function.
- `tasks_periodic/mod.rs`: `pub mod books_review;` (beside line 16) and `pub use books_review::run_books_review;` (beside line 52).
- `daemon/mod.rs`: `DaemonTask::with_default_timeout("books-review", Duration::from_secs(300))` beside line 516; dispatch arm `"books-review" => tasks_periodic::run_books_review(db, config, vault_path).await,` beside line 702. Not added to the Lite list at line 262.
- `Cargo.toml` of `hq-cli`: `hq-books = { workspace = true }` (after WS5 adds the workspace entry).
- Check any test that counts daemon tasks and update the number (grep `"finance-nudge"` in `daemon/mod.rs` tests).

### 4.4 `crates/hq-web`
- New `src/books_review_api.rs` (under 1,500 lines, will be about 200), routes registered like `finance_api::routes` (`router.rs:710`); handlers in the owner area of the router next to `memory_api` (`router.rs:186`):
  - `GET  /api/books/review` returns `{ "v":1, "unsure":[Draft..], "clear":[Draft..], "counts":{...} }`. `Cache-Control: no-store`.
  - `POST /api/books/review/confirm` body `{ "ids": ["r12", ...] }`, `#[serde(deny_unknown_fields)]`, ids parsed with `RowId::parse` (one spelling, `model.rs:11`). Returns `{ "confirmed": [...], "skipped": [{"id","why"}] }`. Max body 64 KB, max 500 ids.
  - `POST /api/books/review/{id}/confirm` for one row (the unsure path).
  - `POST /api/books/review/{id}/edit` body `DraftPatch`; 409 `locked` for a confirmed row, with the reply "make a correction instead".
  - Blocking work through `tokio::task::spawn_blocking` like `finance_api.rs:94`; errors become fixed words (`ledger_not_written`, `locked`, `too_many_ids`, `bad_id`), never an `io` text that might quote a path. No request or response body is logged.
- `lib.rs`: `mod books_review_api;` beside line 26. `Cargo.toml`: `hq-books = { workspace = true }`.
- `profile_gate.rs`: no change (routes are absent from `LITE_API`, so Lite refuses them; test asserts it).

### 4.5 Docs (Rust lane)
- `crates/hq-books/CLAUDE.md`: add "Review: the only two confirm paths are `confirm_bulk` and `confirm_one`; never add a tool that calls them."
- `docs/WHAT_HQ_ASKS.md`: one paragraph under "How to answer": "Drafts waiting for review" appear as one daily card at the time you chose, and only you can confirm them.
- `docs/books/README.md` (WS5): add review list and where its counts go (device only).
- `changelog.d/books-review.added.md`.
- Root `CLAUDE.md` is near its 20 KB cap (19.0K): do not add text there; the books row is WS5's.

## 5. Web and Android lane: files

Both lanes only call the four routes in 4.4. Neither stores a ledger copy: no cache beyond screen state, nothing to local storage, nothing to logs, screenshots disabled is not required but analytics events carry no counts of drafts.

### 5.1 Web (`apps/hq-web`)
- New `src/lib/booksReviewApi.ts` (pattern `memoryApi.ts`, uses `hqJson` from `./hqAuth`): `listReview()`, `confirmBulk(ids)`, `confirmOne(id)`, `editDraft(id, patch)`.
- New `src/routes/books-review.tsx` (file route like `inbox.tsx`; path `/books/review`, the item `link`): zero rows shows "Nothing waits for review"; unsure group first under its own heading with no checkbox on the bulk button path; button "Confirm N clear drafts" sends exactly the ids shown in the clear group; each unsure row has "Look at this one" opening an edit sheet with "Confirm this one". Confirmed rows are not shown here.
- Strings in `src/strings` (the generated `en.gen.ts` is rebuilt, never hand merged: `scripts/resolve-generated.sh`).
- Test `src/lib/booksReviewApi.test.ts`: the bulk request body has only `ids`; the ids are exactly those in the clear group; the unsure group never reaches the bulk body.

### 5.2 Android (`apps/android/app/src/main/kotlin/example/hq/spike/`)
- New `data/HqClientBooks.kt` (pattern `HqClientInbox.kt:20-60`): `suspend fun HqClient.booksReview()`, `booksConfirm(ids)`, `booksConfirmOne(id)`, `booksEditDraft(...)`.
- New `ui/review/` mirroring `ui/inbox/`: `ReviewViewModel.kt`, `ReviewScreen.kt`, `ReviewWords.kt` (all strings in one place like `InboxWords.kt`), `ReviewRules.kt` (pure: `bulkIds(list)` returns only clear ids).
- Entry: the inbox card for `books_review` already opens through its `link` (the Inbox reads `link` from `meta`, `HqClientInbox.kt:30`). The lane worker finds how a `link` path routes in the shell (`ui/shell`) and adds `/books/review`; do not add a bottom-bar place (`crates/hq-web/CLAUDE.md` rule: three places only).
- Tests in `app/src/test/kotlin/.../ui/review/`: `ReviewRulesTest` (`bulkIds` never returns an unsure id for 0, 1 and 50 rows), `ReviewWordsTest` (singular and plural, zero state).
- No Gradle build is run by the planner; the later worker runs the unit tests only.

## 6. Security and privacy boundaries, as tests

- **A model must never confirm.** Structural, not a flag: (1) confirm is two methods in `hq_books::review`; (2) the only callers are `hq-web/src/books_review_api.rs` and nothing else (a test in `hq-books/tests/boundary.rs` or `hq-web` scans every `.rs` file in the workspace except `hq-books`, `hq-web` and tests, and fails on `confirm_bulk` or `confirm_one`); (3) route is behind owner sign-in and origin guard, which an MCP key does not pass; (4) the scan test of section 2 covers `hq-tools`, `hq-mcp`, `hq-agent`; (5) writes to `_data/` are refused for tools (`write_policy.rs:25`, test `the_data_folder_and_traversal_are_refused`, line 113), so a model cannot flip `draft` to `confirmed` by editing the note. Add one test in `hq-tools` that a vault write to `_data/books/ledger.md` is refused (verify the exact ledger path from WS5).
- **Identity is never model-writable.** The confirm routes read no `_hq_*` argument and trust no body field for who is asking.
- **Counts, never text** on the way out: the inbox item, the daemon log line, the web error bodies. `the_item_carries_counts_only` and `list_never_prints_a_name_in_debug`.
- **Adoption data:** nothing about how the list is used (times confirmed, skips) is stored. No telemetry added. `crates/hq-tools/tests/adoption_stays_local.rs` untouched.
- **Boundary:** `tests/boundary.rs` for `hq-books` keeps failing on a model, index, database, vault or network crate; `review.rs` adds no dependency.
- **Stock unchanged:** `BooksConfig::default()` has no time, so no daemon work, no item, no new route reads anything until a ledger exists.

## 7. File ownership by lane

| Lane | Owns | Does not touch |
|------|------|----------------|
| Rust | `crates/hq-books/src/{model,error,rules,note,store,review,lib}.rs`, `crates/hq-books/tests/review.rs`, `crates/hq-core/src/config/{books.rs,mod.rs}`, `crates/hq-core/src/types/value_bus.rs`, `crates/hq-cli/src/commands/start/daemon/**` (books-review task), `crates/hq-cli/Cargo.toml`, `crates/hq-web/src/{books_review_api.rs,lib.rs,router.rs}`, `crates/hq-web/Cargo.toml`, `crates/hq-tools/src` (the `_data` write-refusal test only), docs, `changelog.d` | `apps/**`, `crates/hq-finance` |
| Web | `apps/hq-web/src/lib/booksReviewApi.ts(+test)`, `apps/hq-web/src/routes/books-review.tsx`, `apps/hq-web/src/strings/**` sources | Rust, Android |
| Android | `apps/android/app/src/main/kotlin/.../data/HqClientBooks.kt`, `.../ui/review/**`, its tests, the one shell routing line | Rust, web |

Web and Android depend only on the JSON shape in 4.4; freeze it first (Rust lane publishes the route tests as the contract).

## 8. Build footprint

Compile and test: `hq-books`, `hq-core`, `hq-web`, `hq-cli` (and their dependency closure, which is large for `hq-cli`). Commands once the worker has disk: `cargo nextest run -p hq-books`, `-p hq-core`, `-p hq-web books_review`, `-p hq-cli books_review`, plus `cargo clippy -p hq-books -p hq-web -p hq-cli --all-targets -- -D warnings`. `hq-books` alone stays cheap and holds the core tests, so most work and the main done-when tests need no `hq-cli` build. Web: `cd apps/hq-web && bun run build`. Android: unit tests for `ui.review` only. Planner ran none of these.

## 9. Risks

1. `store.rs` and `note.rs` do not exist yet, so line numbers and the lock API for section 4.1 are unverified. Start by reading them; keep the signatures.
2. Adding `unsure` to `Row` and the note format changes WS5's wire format. Mitigation: do it before WS5 merges (one format), missing column reads as `ok`.
3. The owner can edit a confirmed row in Sheets by hand (WS5: owner edits survive a write), so the lock holds in the API but not in the file. Default: no tamper detection now; recorded as `docs/techdebt/books-confirmed-row-edit-in-sheet.md`.
4. A client could be stale: ids sent are explicit and the server re-reads flags under the lock, so a row flagged after the list was loaded is skipped (covered by `bulk_confirm_never_confirms_a_flagged_draft`).
5. Daemon task at 300 s intervals reads the ledger only after `review_at`; cost is one stat per pass before then. No file is read when unset.
6. `confirm_one` on an unsure row is deliberate (a person looked). If the owner wants a second tap, that is a UI change only.

## 10. Open questions and the default taken

| Question | Default |
|----------|---------|
| Who sets `unsure`? | The code that creates drafts (a parser or an import path, WS5 and later work). WS8 only stores and reads it. A model may create a draft and flag it, never confirm it. |
| Can the person confirm an unsure row at all? | Yes, one at a time through `confirm_one`, never in bulk. |
| Time zone for `review_at` | The owner's saved zone (`owner_prefs::timezone`), else UTC. |
| What if the person never opens the card? | Nothing happens. No auto confirm, no expiry of drafts, a new card the next day only if drafts remain. |
| Where does the list live in the apps? | A page opened from the daily Inbox item (`link`), not a bar place. |
| Bulk size | 500 ids max per request. |
| Name of the single flag | `unsure` (bool), written as the `review` column. |

## 11. Explicitly not built

- Automatic confirmation of any kind, a "confirm all" that names no ids, a timer or rule that confirms, or any model-callable confirm or flag-clear.
- Un-confirming a row (corrections only).
- Detecting hand edits to confirmed rows in the note.
- A push notification carrying counts or names (item is device only).
- Setting `unsure` from content (no scoring, no model); import paths and parsers are other workstreams.
- Customer data removal, search, export, notes on a draft, undo of a bulk confirm, multi-user review.
- Any change to `crates/hq-finance`, its review flow or its nudge.
- A bottom bar place for the list.
