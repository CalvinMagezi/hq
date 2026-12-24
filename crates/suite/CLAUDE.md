# CLAUDE.md for `crates/suite/`

The HQ Suite (Drive, Docs, Sheets, Slides, Dashboard) lives here. Read the repo's root
`CLAUDE.md` first; this file adds what is special about this folder. The plan is
`docs/plans/hq-suite.md`, the note format is `docs/suite/HQMD.md`, the overview is
`docs/suite/README.md`.

## Why a separate folder

The suite is built inside HQ so it shares one release train, one CI and the crates it stands on
(`hq-convert`, `hq-export`, `hq-backup`, `hq-bridge`, `hq-db`, `hq-vault`). It is built so it
can be lifted out later. The rules below are what keep that possible, and a test enforces them.

## Extraction rules

1. No suite crate except `hq-suite-adapter` depends on `hq-agent`, `hq-relay`, `hq-llm`,
   `hq-web`, `hq-mcp`, `hq-tools`, `hq-cli`, `hq-daemon` or `hq-memory`.
2. Only `hq-suite-adapter` registers tools, reads `suite:` config, schedules daemon tasks,
   speaks device actions or adds REST routes.
3. No suite crate reads `~/.hq`, an environment variable, the clock for a decision, or a vault
   path of its own. Paths come in through a small `SuitePaths` value (in `hq-suite-store`).
4. No suite crate opens a network connection or a listening port. The only networking is HQ's
   existing pairing, reached through the adapter by the peer sink.
5. Frontmatter keys the suite adds are flat and start with `suite_` (see `HQMD.md`).

`crates/suite/hq-suite-adapter/tests/boundary.rs` reads every suite manifest and the shipped
source (`src/`) of every crate but the adapter, and fails on a breach of rules 1, 2 (starting
programs), 3 and 4. It also checks that every suite crate is listed below and is a workspace
member, and that its own scanner still sees planted breaches. A later change that needs to cross a line has
to delete the guard first and say why in review.

The test also guards the other direction. Only the crates in `MAY_DEPEND_ON_SUITE` (`hq-cli`,
`hq-tools-office`, `hq-web`) may depend on a suite crate, and only the files in `MAY_NAME_SUITE` may
name one, so `hq-core`, `hq-db`, `hq-tool-api` and `hq-tools` stay free of it and a suite change
never rebuilds them. A stale entry fails too: the lists only shrink or change with a reason.

## Crates

| Crate | Job | May depend on |
|-------|-----|---------------|
| `hq-suite-md` | hqmd: parse, print, validate, patch. Pure, no I/O. | `pulldown-cmark`, `serde*`, `sha2`, `hex`, `chrono` |
| `hq-suite-ingest` | Reads office files for the suite: pictures inside packages, fidelity tier projection from the importer's report | `hq-convert`, `hq-suite-md` |
| `hq-suite-store` | Durable files: atomic writes, media stored by hash, trash in the vault's layout, the shrink journal | `hq-suite-md`, `sha2`, `serde*` |
| `hq-suite-shrink` | Picture decoding with caps, the encoders (lossy WebP through libwebp for photographs), the measurement report, the shrink pipeline (prepare, confirm, undo, recover) | `hq-convert`, `hq-suite-ingest`, `hq-suite-md`, `hq-suite-store`, `image`, `webp` |
| `hq-suite-governor` | Storage report in plain words, a read-only report of `Exports/` and uploads (folders, duplicates by hash, surplus snapshots), orphan media, originals that left the trash, the budget and its eviction order, and `prune` (old dashboard snapshots and exact duplicate uploads, moved to the trash, dry run by default). The clock and budget come in as values | `hq-suite-md`, `hq-suite-store`, `hq-suite-shrink`, `chrono`, `serde`, `serde_json` |
| `hq-suite-docs` | Docs: render a record as a Word file (`hq-export`) and the regenerate check that the render reads back as the same record | `hq-convert`, `hq-export`, `hq-suite-ingest`, `hq-suite-md` |
| `hq-suite-sinks` | Cold storage: a folder the owner keeps, originals sealed one at a time under a recovery code, read back before they count as stored, and the restore drill | `hq-backup` (the sealing), `hq-suite-store`, `serde*`, `sha2`, `hex` |
| `hq-suite-slides` | Slides: a slides note as cards (title, bullets, numbered, paragraphs, code, tables, a two-column layout) and a native `.pptx` writer with no template and no tool | `hq-export` (its markdown reader), `zip`, `thiserror` |
| `hq-suite-xlsx` | Sheets: a native `.xlsx` writer for `sheet` blocks: typed cells and number formats, real formulas with cached values from `hq-suite-calc`, formulas outside the engine's function list written as text | `hq-suite-calc`, `hq-suite-md`, `zip`, `thiserror`; exchange options (hidden id column, hidden marker sheet, locked and unlocked columns, advisory protection, literal text) |
| `hq-suite-patch` | Changes to Excel, Word and PowerPoint files from elsewhere that rewrite only what a change names (`office_open` `set`); saved formula results from `hq-suite-calc` | `hq-suite-calc`, `roxmltree`, `zip`, `thiserror` |
| `hq-suite-exchange` | Spreadsheet exchange, no I/O: the publish spec, the hidden `_hq` marker and layout hash, the snapshot read back from published bytes, `recognise`. Publish and read back (`read_back`, by row id, no apply); nothing calls it yet. The snapshot records the workbook's sha256 and its canonical path. Reads through `hq-convert`'s capped formula reader, which scans every part first (`ingest/sheet_guard.rs`) | `hq-convert`, `hq-suite-md`, `hq-suite-xlsx`, `serde`, `sha2`, `hex`, `thiserror` |
| `hq-suite-calc` | Sheets: a spreadsheet formula engine (parse, evaluate, cycles, errors). Pure computation; the clock for `TODAY()` is passed in, never read | `thiserror`, `regex` |
| `hq-suite-adapter` | The only crate that knows HQ: config, tools, CLI glue, daemon task, device actions, REST | everything |

The plan names more crates (governor, sinks, render, calc, one per tool).
They are added in the milestone that needs them, not before: an empty crate is debt.
A crate that is added gets a row here and an entry in the `CLAUDE.md` of the crate that reaches it if it
has an entry point.

## Working here

- `cargo test -p hq-suite-md` and friends, not the whole workspace.
- Tests use synthetic content only. Real files never enter the repo. The golden corpus under
  `hq-suite-md/tests/corpus/` is invented; regenerate outlines with
  `UPDATE_GOLDEN=1 cargo test -p hq-suite-md --test corpus` and read the diff.
- Anything a person did not ask to change is returned byte for byte. If a change to the parser
  or printer breaks that, the change is wrong.
- User-facing strings go through a string table from the first screen so more languages can be
  added. English first.
- The measurement tool prints numbers and format classes only: no file names, no paths, no
  content. Keep it that way.
- Adoption data about the suite stays on the device (`docs/security/ADOPTION_DATA.md`).

## Where this is documented from the root

| What | Path |
|------|------|
| HQ Suite (Drive, Docs, Sheets, Slides, Dashboard; `hq suite`, cargo feature `suite`, on by default): hqmd notes with typed blocks, shrinking documents to the small record, storage governance. Built inside this repo, behind rules a test enforces so it can be lifted out | `crates/suite/` (read `crates/suite/CLAUDE.md` first), `hq-suite-md` (the hqmd parser, printer, validator and patch API; spec `docs/suite/HQMD.md`, golden corpus in `tests/corpus/`), `hq-suite-ingest` (pictures in packages, tier projection), `hq-suite-store` (atomic files, content-addressed media in `_media/cas/`, trash, the shrink journal), `hq-suite-shrink` (picture codecs with pixel caps, candidate encoders, `hq suite measure`, the shrink pipeline `pipeline.rs` and its crash-matrix test), `hq-suite-adapter` (the only crate that knows HQ; `tests/boundary.rs` is the extraction guard), `crates/hq-cli/src/commands/suite.rs`, `crates/hq-tools-office/` (the `office_file` tool: the only place a chat tool meets the suite), `docs/suite/` (`README.md`, `HQMD.md`, `MEASURE.md`, `SHRINK.md`), plan `docs/plans/hq-suite.md` |
