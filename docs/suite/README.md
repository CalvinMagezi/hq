# HQ Suite

A small office suite inside HQ for people whose phone is their only computer. It keeps their
documents in the smallest form that is still faithful, helps them put the originals somewhere
they own, and shares work back out as Word, Excel, PDF and PowerPoint files.

Status: the storage layer (shrink, governor, sinks and recovery), the docx, xlsx and pptx writers, a
formula engine, and editors on the web and the phone for sheets, decks and dashboards are built. HQ itself
can make a note (`office_create`, with starter templates), change part of one (`office_edit`), leave
review comments, and export it as Word, Excel (with native charts), PowerPoint, PDF or a PNG snapshot.
The plan's status log (`docs/plans/hq-suite.md`) is the full record, and what is not done yet is
listed under "Next" there.

## The problem

Office files arrive over chat apps and downloads. On a budget phone (the planning target is 32 GB
with about 5 GB free), a hundred or two of them and their duplicates fill the space the phone
needs to run. They are also opaque to HQ until converted, and many of these users have no
computer, no paid cloud storage and expensive mobile data. Losing the phone must not mean losing
the files.

## What it does

- **Shrink.** Turn an imported file into its record: plain markdown plus media stored once and
  recompressed. Show a preview first. The original leaves the phone only with consent, to a
  place the user owns or to a 30-day trash. Nothing is lost silently.
- **Govern storage.** A budget the user sets, a plain report, and an order in which disposable
  data goes first. The record is never touched.
- **Share.** Render a note as docx, xlsx, pdf or pptx.
- **Edit small things well.** Docs, Sheets, Slides and a Dashboard as small editors over markdown.

Out of scope for v1: live co-editing, teams, any server or object store, macros, pivots, array
formulas, animation, and a desktop or native UI.

## Where things are

| What | Where |
|------|-------|
| The note format | [HQMD.md](HQMD.md) |
| The plan and milestones | [../plans/hq-suite.md](../plans/hq-suite.md) |
| Rules for the code | `crates/suite/CLAUDE.md` |
| Measuring real files | [MEASURE.md](MEASURE.md) |
| Making a document smaller | [SHRINK.md](SHRINK.md) |
| Changing someone else's file in place | [EDIT_IN_PLACE.md](EDIT_IN_PLACE.md) |

## Why inside this repository

The suite stands on crates that change often and pin exact versions (the importer, the
exporter with its Typst pins, backup, pairing). A second repository would mean a cross-repo
change for nearly every new format, a second release train, and a second CI. HQ's own newer
parts (`hq-net`, `hq-edge`, `hq-bridge`, `hq-backup`) all landed as crates behind features. The
suite follows that, in its own folder, with a test that keeps it extractable. Revisit at the end
of M2. Extraction triggers (any two): a consumer outside HQ needs the engine without the hub;
suite release cadence or CI cost clearly hurts HQ; the binary budget cannot be met with feature
gating; the suite is to be licensed separately.

## Docs: a note as a Word file

```bash
hq suite docx Notebooks/Inbox/report.md      # writes report.docx beside it; never replaces a file
hq suite check Notebooks/Inbox/report.docx   # read it, render it, read the render, compare
```

`docx` renders a note with its pictures (the ones linked from the media store are embedded). `check`
is the regenerate check from the conversion contract: it reads a Word file into a record, renders
the record, reads that, and requires the two records to be equal on headings, paragraphs, lists,
tables, links and the pictures they hold. It does not prove what the first read never saw, so the
preview's list of what a shrink leaves out stays the guard for that.

## What opens, and in what

The `Suite files open` workflow (`.github/workflows/suite-files-open.yml`) runs on a pull request that
touches `crates/suite/**` or `crates/hq-export/**`. It writes one Word file, one Excel workbook with a
native chart of every kind (bar, line, pie, donut, area, stacked bar, scatter) and one PowerPoint deck
with the suite's own writers, forces LibreOffice's Word, Excel or PowerPoint importer on each, and
converts it to PDF. It fails on a file the importer rejects, a non-zero exit, no PDF, an empty one, or
a page missing the text that was put in (including each chart's title). The test is
`crates/suite/hq-suite-adapter/tests/office_files_open.rs`; it is `#[ignore]` because it needs
`soffice` and `pdftotext`, and runs by hand with
`cargo test -p hq-suite-adapter --test office_files_open -- --ignored`.

What this proves: LibreOffice can read what the suite writes, so the package is well formed and each
part is one a reader accepts. What it does not prove: that Microsoft Word, Excel or PowerPoint opens
the same files without a repair prompt. LibreOffice is forgiving where Microsoft's apps are strict.
The only way to close that is to open one file of each kind in the real apps by hand, which has not
been done (`SLIDES.md` records Keynote for decks).

## Scheduled dashboard snapshots

A daemon task, `suite-dashboard-refresh`, can write a PDF and a PNG snapshot of dashboard notes on a schedule. It is off by default:

```yaml
suite:
  dashboard_refresh:
    enabled: false
    every_minutes: 1440          # the daemon looks every 10 minutes; below 10 acts as 10
    notes:                       # vault-relative paths, at most 20
      - "Notebooks/Sales dashboard.md"
    files:                       # sheets, documents and decks to export too, at most 20
      - note: "Notebooks/Weekly tasks.md"
        format: xlsx             # xlsx, csv, docx, pptx or pdf; which one a note allows depends on its kind
```

Each run renders every listed note the way the Export sheet does (numbers with labels, charts as tables of their values, tiles and plots reading other notes included) into `Exports/<yyyy-mm>/<name>-<yyyy-mm-dd>.pdf` and `.png` (with the time added when `every_minutes` is under a day). Nothing is overwritten: a second file the same day gets `-2`. One line per run goes to the daemon log, saying how many notes were snapshotted and naming any that failed. It also leaves one inbox item per snapshotted note ("<name> snapshot is ready") with a button that opens the PDF, and one item naming the notes that failed, so a scheduled run is seen and a broken note is not silent. These items stay on your own devices: the source is device-only, so no push service ever receives a note's name (the topic is Upkeep, which you can silence). The time of the last run lives in `_data/suite/` in the vault.

Nothing prunes these on its own. `hq suite prune` reports which snapshots are beyond the newest 7 of each listed dashboard (and older than 7 days), and which uploads under `_media/<date>/` and `_media/web/<date>/` are byte-for-byte duplicates that no note or chat message mentions. It changes nothing without `--apply`; with it, files move to `_trash/<day>/` (kept 30 days) and each move is logged in `_data/suite/prune-log.jsonl`. It never looks at chats, notes or exports it did not recognise by name.

`files` makes the same file the Export sheet and the chat's `office_export` make (`Exports/<yyyy-mm>/<name>-<date>.<ext>`, real formulas in a workbook) and leaves an inbox item that opens it, one per file. It exports the note as it is: a note whose numbers come from somewhere else still has to be updated by whatever updates it. The task acts when either list has something in it, a note in a folder HQ keeps private is refused, and a file type or note kind that does not fit is named in an item instead of skipped. `hq suite prune` keeps the newest 7 of each and moves older ones to the trash.

The task sends nothing anywhere. Delivering a snapshot to a chat is an explicit act through `file_deliver`.
