# The PDF of a deck is a portrait document, not one landscape page per slide

**Reason skipped:** a slide-shaped PDF needs its own layout in the Typst writer (a page per card, large type, columns, the house theme), which is a writer of its own. The Word, PowerPoint and Excel files were the ones that looked unfinished, so they were fixed first.
**Date:** 2026-12-07
**Where:** `crates/hq-export/src/typst_markup.rs`, `crates/hq-tools-office/src/author.rs` (`export_snapshot`)
**Remove when:** `office_export` of a deck as `pdf` writes one landscape page per card.

Until then a deck sent as a PDF reads as a document with a heading per slide. The tool's `fidelity` line does not say so. When a deck is going out to someone, export `pptx` and let the owner save it as a PDF from PowerPoint or Keynote.
