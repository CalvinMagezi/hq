# Moving a finance workbook off Google Sheets

`hq suite import-workbook` turns an `.xlsx` file into one native sheet note on your own machine.
No network, no model, nothing leaves the computer. The Google Sheet is never touched, so the move
can be undone by deleting the note.

## Steps

1. In Google Sheets: File, Download, Microsoft Excel (.xlsx). Do this yourself; HQ never signs in
   to Google for this.
2. `hq suite import-workbook ~/Downloads/Tracker.xlsx --title "Household finances"`
3. Read the report it prints. Open the note from the path it names.

The note goes in `_data/imports/` unless you pass `--folder`. `_data` is private: agent read tools
refuse it, the search index and embeddings never walk it, and `hq backup` seals it with the rest of
the vault. Keep a finance workbook there.

## What comes across

- Every visible tab becomes one `sheet` block of the note, named like the tab. A formula can still
  read another tab (`=Inputs!B3`, `='Monthly Summary'!A5`). Hidden tabs are left out and named.
- Cells keep their positions, so `B7` is still `B7`. The first row of a tab is the block's header
  row (a name used twice there gets ` (2)`).
- Dates come in as spreadsheet serial numbers in a column typed `date`, which the grid shows as
  `YYYY-MM-DD`. They can be compared and added to, as in Excel.
- A formula the engine can calculate stays a formula, and its answer is compared with the value the
  file saved. A difference is listed by cell address (never the value), so a wrong total cannot hide.
- A formula it cannot calculate is replaced by the value the file saved, and the report counts them
  by cause (a function name, "syntax the engine cannot read", "a shared formula"). In a Google
  workbook the usual causes are `ARRAYFORMULA`, `FILTER`, `SORT`, `UNIQUE`, `VSTACK`, `MAP`,
  `GOOGLEFINANCE` and array arithmetic inside `SUMPRODUCT`. Those cells are history: they do not
  update when the data under them changes.
- `TODAY()` and `NOW()` work in the note. They are not compared with the file, since the file's
  value is from the day it was downloaded.

## What does not come across

Charts, conditional formatting, number formats other than dates, column widths, comments and data
validation. Text that looks like a number (an account or phone number) is read as a number by the
engine; the report counts those cells. The cell's text keeps its leading zeros.

## After the move

New mobile-money transactions keep coming in through `hq finance import` into the ledger
(`docs/finance/README.md`). The imported workbook is the archive and the plan tabs; where a summary
was an array formula in Google, rebuild it as a plain `SUMIFS` row or a `tile` over the ledger.
`docs/suite/SHEETS.md` lists what the engine calculates.
