# Books: a small business ledger

`hq-books` keeps customers, what they agreed to pay, the instalments they paid and the corrections
to either, on your own machine. This page is the data-flow review: where a copy of the data can be,
and what keeps it from going further. Status: library only, nothing calls it yet (the review list and confirm calls are in `hq_books::review`).

## The shape

- `_data/books/customers.md`: a Sheets note, one row per customer (`id`, `name`).
- `_data/books/ledger.md`: a Sheets note with one row per entry: `id`, `status` (`draft` or
  `confirmed`), `kind` (`agreed` or `payment`), `customer`, `date`, `source`, `against`,
  `corrects`, `review` (`ok` or `unsure`) and `amount`, written in major units as a decimal
  (`12.50`; the crate itself counts in minor units). The first ten columns stay in this order;
  extra columns may follow them. Tiles in the note (Agreed, Received, Waiting for review, Unsure) are computed by the
  HQ Suite, and count `confirmed` rows only.
- Set-up: `Books::init` is the only call that creates the two notes, with the currency you give.
  Adding a customer or a row before it is an error. A second `init` with another currency, or on
  a folder that holds only one of the two notes, is an error too.
- Instalments: several `payment` rows point `against` one `agreed` row. Add a tile with
  `where="against=r1"` to see what has been paid on one agreement.
- Removing a customer leaves any table line that has more cells than its header (a hand edit
  broke it) and reports how many name that customer. The removal is not complete until they are fixed.
- Owner tiles: write `from=A1:J100000`, the range the crate's own tiles use. The Suite reads at
  most 100,000 table rows, rows past the table are empty and match no `where`, and the tile never
  needs moving when rows are added. The Suite refuses a table above 100,000 cells, so the ledger holds
  at most 9,999 rows and the customer list 49,999 (fewer with extra columns).

## Corrections

A confirmed row is never edited. To fix it, add a row that points at it in `corrects`, with the
same kind, customer and agreement, and the change as a signed amount (`-50.00` takes 50 off).

| Case | Result |
|------|--------|
| Correction of a correction | Refused. Correct the original again instead |
| Draft correction | Allowed, counts for nothing until confirmed |
| Confirmed correction of a draft row | Refused |
| Correction of a missing id | Refused |
| Several corrections of one row | Allowed. The original plus all its confirmed corrections stays at or above zero |
| A wrong draft | `Books::discard_draft` removes draft rows only, and not one another row points at |
| Confirmed payment against a draft agreement | Refused |
| Payments adding up to more than was agreed | Allowed (overpayment is not an error) |
| A row correcting itself, or a loop | Refused |
| A change that takes the row below zero | Refused |
| A confirmed row marked `unsure` | Refused |

## Where a copy can be, and why it goes no further

| Place | Holds | Kept closed by |
|-------|-------|----------------|
| `hq-books` in memory | Rows and names while a call runs | The crate has no dependency on a model, vault, database or network crate (`tests/boundary.rs`) |
| `_data/books/customers.md` | Customer names | `_data` is a private vault folder: vault read tools refuse it and the listing skips it. File mode 0600, folder 0700 |
| `_data/books/ledger.md` | Customer ids, dates, amounts. No names | Same as above |
| Web Suite API and the PWA | Names and amounts, when the owner opens or edits a books note | They serve and edit any vault path, `_data` included, for the signed-in owner. The edit keeps the file's mode (0600). They do not take the books lock: see `docs/techdebt/books-suite-edit-no-lock.md` |
| `_data/books/exchange/` | A snapshot of each published workbook: names, amounts, the path it went to | Same private folder, mode 0700, files 0600 (forced on every publish). `remove_customer` deletes every file in it |
| A published workbook (`.xlsx`) | Names and amounts, wherever the owner put it | HQ does not control it: it is a file outside the vault. Removing a customer cannot reach it, and HQ refuses to publish over it afterwards (no snapshot on record) |
| Temp file next to each note | The same text, for an instant | Atomic replace; a stale one is deleted before the next write |
| Search and embeddings | Nothing | The index walks `Notebooks/` only and skips `_data` |
| Chat and model context | Nothing | Agents reach notes through vault tools, which refuse `_data`; errors and `Debug` carry ids, never names |
| Logs | Ids and line numbers | `Error` has no text from a person |
| Backups | Both notes, inside the archive | `hq backup` seals the archive (`docs/BACKUP.md`). Copies you make by hand are not covered |
| Disk blocks after a removal | Possibly old text | Removing a customer rewrites both notes; the filesystem may keep freed blocks. Use full-disk encryption |

## Data rights

`Books::remove_customer` deletes one customer and every row that names them from both notes. It
finds the `customer` and `id` columns by header and drops every matching table line, indented ones
too, without reading or checking any other row, so a hand edit elsewhere cannot stop it. It deletes
both temp files a crashed write may have left. It also deletes every file under
`_data/books/exchange/` (the snapshots of published workbooks, whoever they were about) and counts
them in `Removal::exchange_files`. A workbook already published outside HQ still holds the name: delete
it yourself. Publishing over it is then refused, because the snapshot that proves HQ wrote it is gone.
Publishing holds the same write lock from reading the rows to the last rename
(`Books::with_write_lock`), so a removal waits for it and then sweeps what it wrote. Ids are never reused: the counters stay. It does not
touch earlier backups, the filesystem's freed blocks, or names typed into other notes.

## Limits

- Writes take an in-process lock and an advisory file lock on `_data/books/.lock`, so two `hq-books`
  writers (two processes) queue. The Suite's own cell edit does not take that lock yet, so an edit
  made at the same instant as a books write can be lost (`docs/techdebt/books-suite-edit-no-lock.md`).
- A path that is a symbolic link anywhere on `_data/books/<file>` is refused. An existing books
  folder with a looser mode is set back to 0700 on the next write.
- A counter that is missing or unreadable in a note's front matter is an error, never a default.
  A leading byte order mark is ignored when reading and is not written back.
- A note whose first ten (ledger) or two (customers) columns are not in order is refused, also when
  it has no rows.
- An amount is at most 10^13 minor units and the sum of all absolute amounts at most 10^13. The Suite
  adds the written decimals as floats and shows 15 significant digits, so this keeps totals exact.
- Confirming a row changes only the text of its status cell: spacing and every other cell stay as
  written. A note that mixes `\n` and `\r\n` endings is rewritten with the one the first line uses.
- A tile with no matching rows shows the Suite's "no numbers" error, for example Received before the
  first payment.
- Not built: any caller of the review calls (web route, daily card, apps) and un-confirming a row.

## Review

`Books::review_list` returns the drafts, unsure first, each group oldest date first. It holds
customer names, so it is for the owner's screen only and its `Debug` hides them. Every row is added as
a draft: `add_row` and `add_rows` refuse a row marked confirmed. There are two ways to confirm, and no
other:

- `confirm_bulk(ids)` takes at most 500 ids. It confirms the clear drafts and reports every other id
  with a reason (`Unsure`, `Unknown`, `AlreadyConfirmed`, `Duplicate`, `TargetNotConfirmed`,
  `AgreementNotConfirmed`). A correction or payment goes through with the row it points at in the same
  call. The flag is read from the file under the lock, so a stale list cannot confirm a row flagged after
  it was shown. If the final set breaks a rule (for example two draft corrections that together take an
  original below zero) the call fails, names one row and writes nothing. One overdrawing draft therefore
  blocks the whole batch: discard or edit it, or leave its id out, and call again.
- `confirm_one(id)` confirms one draft, flagged or not, and clears the flag as it does.

`edit_draft` changes a draft's date, amount, customer, agreement or flag. A confirmed row answers
`Locked` to every edit; fix it with a correction row. Counts for a daily card come from this list and
stay on the device.
