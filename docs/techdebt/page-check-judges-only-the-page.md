# `e2e`'s `page` judges only the page's own path

**Reason skipped:** the tool has no way to ask the chat's gate about one file at a time.
**Date:** 2026-12-29
**Where:** `crates/hq-tools/src/e2e/local.rs`, `crates/hq-tools/src/e2e/checkout/site.rs`

The chat's gate judges `path` as it judges a `read_file` of it. The further files a page names are
read by the tool with no gate in front: they must lie in the page's folder, hidden files and the
vault's `_data` are never taken, and files the secret list names are left out. The owner's folder
egress rules (`egress.rules`) and the outside-text mark are not applied to them one by one, so a page
that names a file from a ruled folder below its own would put that file's words before the model.

Fix: hand the tool a check from the gate, asked once for each file.
