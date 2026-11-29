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
- **Removal is lenient.** `remove_customer` reads columns by header and never parses or validates
  rows, so a hand edit elsewhere cannot block a data-rights request.
- **Owner edits survive.** A note that exists is edited line by line (`note.rs`); `confirm` changes
  only the status cell's text. Mixed line endings are normalised to the first style. A line counts
  as a row exactly as the Suite counts it (trimmed first). Text, `source` included, goes through
  `cell.rs` (formula guard, pipe and backslash escape, controls become spaces).
- Money is `i64` minor units with checked arithmetic. One amount is at most 10^13 and the sum of
  absolute amounts at most 10^13: the Suite adds the written decimals as f64 and shows 15 digits.
- Not built: clearing `unsure`, and any review or confirm-list feature.
- For a later review list use `Books::drafts`, `confirm` and `discard_draft`; for data rights use `remove_customer`.
