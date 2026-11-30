# CLAUDE.md for `crates/hq-books/`

A small business ledger: customers, instalments and corrections. Read `docs/books/README.md` first:
it lists every place a copy of the data can go and why each is closed. Built the way `hq-finance`
is, with one difference: this ledger holds customer names.

## Rules

- **No path to a model, an index or the network.** The manifest depends on `chrono` only (dev:
  `rand`, `tempfile`). `tests/boundary.rs` is an allowlist: any other dependency, a `package =` rename
  or a target-specific table fails it.
  A feature that needs one belongs in another crate that takes values from this one.
- **Everything with a name lives under `_data/books/`** (`ledger.md`, `customers.md`). `_data` is
  private: agent read tools refuse it. Errors and `Debug` output carry ids and line numbers only,
  never a name (`Customer`'s `Debug` redacts it). Do not add a field that carries typed text to
  an error or a receipt.
- **A confirmed row is never edited.** A mistake is a new row with `corrects` set and a signed
  amount. The rules are in `rules.rs`: no correction of a correction, any number of corrections of
  one original while it plus its confirmed corrections stays at or above zero, no missing target, no
  cycle, a confirmed correction needs a confirmed target, a confirmed payment needs a confirmed
  agreement. Overpayment is allowed. `discard_draft` removes drafts nothing points at. Bad input is
  an error; nothing is guessed or clamped.
- **`unsure` rows stay drafts.** `rules::validate` refuses a confirmed row marked unsure.
- **The Suite does the maths.** Rust never computes a display total. `amount` is the last column
  of the ten canonical ones because a tile with `where` sums the last column of its range; every
  tile reads `A1:J100000` and is never moved, and a note whose canonical columns are out of place
  is refused. `hq-suite-adapter/tests/books_ledger.rs`
  proves the Suite reads what this crate writes; change both together. The Suite groups digits
  only for `ugx` and `int`, so other currencies show a plain number.
- **Ids are never reused.** Counters live in the note front matter and never drop below the
  highest id in use. A missing or unreadable counter is `BadNote`. Removing a customer keeps them.
- **Only `init` creates the notes.** Other writes return `NotInitialised`; `init` refuses a different
  currency or a half-present pair. Every write holds the in-process mutex and a file lock on
  `_data/books/.lock`, refuses symlinks on the books path and tightens the folder to 0700.
- **`_data/books/exchange/` is owned here.** It holds the snapshots of published workbooks (names in
  plain text). `remove_customer` deletes every file in it and counts them in `Removal::exchange_files`;
  `EXCHANGE_REL` is the one name of the folder. `with_write_lock` lets a caller (the exchange publish)
  hold the books write lock around its own work, so a removal cannot interleave. Not reentrant.
- **Removal order is the crash plan.** `remove_customer` sweeps the snapshots first, then the ledger
  rows, then the customer line, so a crash leaves the customer to prompt a rerun. An id that never
  existed (not below the id counter, not in the notes) changes nothing, snapshots and temp files
  included. `remove_customer_failing_before` is the test hook for a crash between steps.
- **Removal is lenient.** `remove_customer` and `customer_lenient` read columns by header (`id`, `name`,
  and the ledger's `customer`) and never parse or validate other rows, so a hand edit elsewhere cannot
  block a data-rights request. An id counts as having existed when its line, a ledger row or the counter says so.
- **Owner edits survive.** A note that exists is edited line by line (`note.rs`); confirming and editing a draft
  change only the cells that differ. Mixed line endings are normalised to the first style. A line counts
  as a row exactly as the Suite counts it (trimmed first). Text, `source` included, goes through
  `cell.rs` (formula guard, pipe and backslash escape, controls become spaces).
- Money is `i64` minor units with checked arithmetic. One amount is at most 10^13 and the sum of
  absolute amounts at most 10^13: the Suite adds the written decimals as f64 and shows 15 digits.
- **Every row enters as a draft, and the only two confirm paths are `confirm_bulk` and `confirm_one`**
  (`review.rs`). `add_row` and `add_rows` refuse a `NewRow` with `Status::Confirmed` (`BadInput("status")`),
  and the old public `confirm` is gone, so nothing confirms without a flag check. Never add a tool or
  model-reachable caller of them, and never add an unconfirm. `confirm_bulk` reads the flag from disk under
  the lock, skips flagged, unknown, confirmed, repeated and dependent-on-an-unconfirmed-row ids with a `Skip`
  reason, and is all or nothing on the final validation: one candidate that overdraws its original
  (`NegativeResult`) blocks the whole batch, so discard or edit that draft, or leave its id out, and call
  again. `confirm_one` takes a flagged draft and clears its flag in the same write. `edit_draft` returns
  `Locked` for any confirmed row, the flag included, and can set or clear `unsure` on a draft. Tests seed a
  confirmed row with `Seed::seed` in `tests/common.rs` (draft, then `confirm_one`).
- For the review list use `Books::review_list`; `discard_draft` removes drafts; data rights use `remove_customer`.
