# Spreadsheet exchange: reading a returned workbook

HQ publishes the books ledger as an `.xlsx` workbook (`hq-suite-exchange`, the adapter's
`exchange.rs`). A person edits it in Excel, LibreOffice or Google Sheets. This page covers the next
step: reading the returned file and turning the edits into ledger drafts.

**No command, tool, daemon task or web route calls any of this yet.** It is library code with
tests. There is no CLI, no shared-folder transport and no automatic pull.

## The pieces

| Piece | Where | Job |
|-------|-------|-----|
| Reader | `hq-convert` `ingest/sheet_formulas.rs`, guard in `sheet_guard.rs` | Cells with value, formula text and a `shared` flag, under hard caps. One reader serves the snapshot and read back, so text is compared like with like. |
| `read_back` | `hq-suite-exchange` `diff.rs` | Compares a returned file with the snapshot by row id and returns at most 1,000 changes. Applies nothing. |
| `read_returned`, `plan_apply`, `apply` | `hq-suite-adapter` `exchange_apply.rs` | Finds the snapshot by the file's marker, turns changes into ledger work, applies it once. |

## What a change is

- **Edited**: a cell in a column the person owns (customer, date, amount). Carries `formula_unsure`
  (the cell is part of a shared formula, whose text is a template that cannot be compared) and
  `unsafe_formula` (external or DDE syntax, unknown functions, over 8,192 characters; the formula
  text is dropped from the change).
- **HqColumnTouched**: a cell in a column HQ owns was changed. Sheet protection is advisory, so
  this is how HQ copes when it is bypassed. Never applied.
- **NewRow**: no id and something in it. **Removed**: the row is gone or its id was cleared.
  **UnknownId**, **Duplicate** (a copied row): listed. A duplicate blocks the whole file.

A returned file is refused, with a fixed sentence, when it has no HQ marker, belongs to another
file (`WrongFile`), comes from an earlier publish (`OlderPublish`), or its columns are not the
published ones (`LayoutChanged`). "Earlier publish" is the fourth line of the hidden `_hq` sheet: a
random id given to every publish, so even a publish of unchanged rows is a new one and the file
from before it is refused.

## What apply does

`apply` takes the file as `read_returned` gave it and makes the plan itself, under the lock
`publish` uses, from the live ledger and the live snapshot. A plan cannot be built by hand or be
older than the ledger it is applied to.

- A changed amount on a **confirmed** row becomes a correction draft: a new row with `corrects`
  set and the signed difference (checked subtraction, range-checked). The confirmed row is never
  edited and nothing is confirmed. An amount edit on an original that has any correction,
  draft or confirmed, is held: its amount column shows the original amount, not the effective one.
- A changed amount, date or customer on a **draft** edits the draft.
- A row is applied only when the ledger's row is still, in every column, what was published.
  Otherwise its changes are held as stale (a draft edited or confirmed in HQ since the publish).
- If any change on a row is held, or a cell HQ owns moved on it, every change on that row is held
  and the row is reported once. Part of an intended change never lands alone.
- A file is blocked whole, like one with copied rows, when in the customer, date or amount column
  two or more of the changed rows took what another changed row had published (a sort of that
  column). Each column is judged on its changed rows alone, so one extra edit does not hide a
  sort; two unrelated edits do not block.
- A **new row** becomes a draft when its customer name equals exactly one customer's name, its
  date is `YYYY-MM-DD` and its amount is a positive number. Nothing is guessed. A filled HQ cell
  holds the row. A new row is always a draft of kind `agreed`: a payment is entered in HQ, since
  filling the `kind` cell holds the row.
- **Formulas.** Formula text never reaches the ledger. A formula in a customer, amount or date cell
  holds the change, because its cached value is whatever the program that saved the file left there.
- Everything held is returned with a reason and no cell text.

## What is guaranteed about "once"

A publish is used once. Before the first row is written, the publish id and the file's hash are
recorded in `_data/books/exchange/<file id>.state.json` (mode 0600). From then on:

- the same bytes may finish an interrupted run: rows whose tag (`xl:<16 hex of the file's
  sha256>:<n>`) is already in the ledger are skipped, the rest are added, and draft edits repeat
  harmlessly. Each row is its own all-or-nothing write;
- any other file of that publish (a re-saved copy, a second person's copy) is refused with a plain
  sentence: while the run is unfinished it says to apply the first file or publish again, and after
  it finished it says another copy was applied and to publish again;
- when the run finishes, the same bytes are refused as already applied;
- a run with nothing to add or edit (an unchanged file, or one where everything is held) writes no
  state and uses nothing up;
- publishing replaces that workbook's state file, so an unreadable one cannot block a new publish.
  Until then an unreadable state refuses the current file with a plain "could not be saved" error;
  delete `<file id>.state.json` by hand, or publish again.

Known limit: the recorded hash is of the exact bytes. A cloud client that rewrites the same file
after a crash makes it a different file, which is refused until the person publishes again.
After a crash, a correction draft the owner deletes before the resume is added again, because its
tag went with its row.

Only the ledger's rule rejections count as refused. Any other failure (an unreadable ledger note, a
full ledger, a failed disk write) stops the run and leaves it unfinished and resumable.

Not covered: two processes applying at the same moment
(`docs/techdebt/exchange-apply-cross-process.md`), and the owner changing a draft in HQ in the
instant between the plan's read of the ledger and its write.

## Hostile files

The returned file is input from someone else. The guard scans every part before the spreadsheet
library opens it and refuses macros, external links and hyperlinks, embedded objects, doctypes and
UTF-16 parts, repeated attributes, counts and references that would size an allocation, and
anything past the row (20,000), column (100) and cell (500,000) caps, a cell of more than 32,767
characters, and more than 32 MiB of cell and formula text in all (checked before each copy, so one
long shared string used by many cells cannot multiply). The row and column caps count position, so
one stray far cell refuses the file (`docs/techdebt/exchange-reader-position-caps.md`). Errors and `Debug` output
carry no names, cell text or amounts. The tests that exercise a size limit use small limits or
values just over the limit.

## Not built

A command, the shared folder, the daemon pull, a publish that refuses to overwrite unread edits,
corrections of dates, draft edits of customers by id, and reading `.ods` or `.xls` (refused with
"save as .xlsx"). Real Excel and Google Sheets exports have not been tested; the reader is tested
on hand-built files shaped like theirs.
