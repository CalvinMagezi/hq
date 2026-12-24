# Changing a file in place leaves some edits to an office program

**Reason skipped:** the first version covers cell changes, which is what the daily trackers, quotes and decks need.
**Date:** 2026-12-23
**Where:** `crates/suite/hq-suite-patch/src/xlsx.rs`, `crates/suite/hq-suite-patch/src/text.rs`, `crates/suite/hq-suite-patch/src/runs.rs`
**Remove when:** each limit below is either built or judged not worth building.

Left out of the first version of `office_open` `set` (`hq-suite-xlsx` `patch.rs`, `recalc.rs`):

- The first cell of a shared formula cannot be changed (the cells below copy it). Doing it means
  writing the formula out in each of them first.
- Chart parts keep their saved numbers, so a viewer that draws from them shows the old chart until
  the file is opened in a spreadsheet program.
- Rows, columns and tabs cannot be added or removed, and cell formatting cannot be changed.
- A workbook with macros, links to other files or embedded objects is refused by the capped reader,
  even though the patcher would copy those parts untouched.

- Word and PowerPoint: no new table rows or slides, nothing inside a Word text box, and no check
  that longer words still fit a slide's box.
- SmartArt, chart titles and Word comments and footnotes are not listed, so they cannot be changed.

Not checked: files saved by Microsoft Office itself, and opening a changed copy in Office or on a
phone. The check was LibreOffice on files made with openpyxl, python-docx and python-pptx.
