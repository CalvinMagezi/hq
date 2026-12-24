# PDF forms are read inside the HQ process

**Reason skipped:** the separate reader process (`hq read-pdf`) only reads text, and filling needs a command of its own for it.
**Date:** 2026-12-24
**Where:** `crates/hq-convert/src/pdf_form/`, `crates/hq-tools/src/pdf_form.rs`
**Remove when:** `pdf_form` reading, filling and drawing run in a second process with memory and time limits.

The structure checks run first and the work has a 32 MB stack, so nesting cannot end HQ. A file
crafted to take all the memory still could, and one whose page tree repeats itself could keep one
tool call busy for a long time.
