# Tool collaborators are still process-wide cells, not fields of `ToolServices`

**Reason skipped:** `ToolServices` now carries the data every factory needs (vault, database, configuration, the chat turn's identity and provenance, the shared file state), and the duplicated `set_search_peer` call is made once in `build_tools`. The collaborators the web server and the CLI install at start-up are read many calls deep, by functions that hold no tool handle, so moving them is a change to each reader and not a one-line edit. It was left out so the catalogue could merge on its own.
**Date:** 2026-12-19
**Where:** `crates/hq-tools/src/harness_session/delegator.rs`, `crates/hq-tools/src/harness_session/parent_reporter.rs`, `crates/hq-tools/src/ask.rs` (`install_runner`), `crates/hq-tools/src/harness_session/edge/live.rs` (`install_coder`, `install_backend`), `crates/hq-tool-api/src/office.rs` (`set_picture_source`, `set_note_listener`), `crates/hq-tools-web/src/web/peer.rs` (`set_search_peer`)
**Remove when:** two teams in one process need different collaborators (the team record work, T4), or sooner if one of these is read through a tool field anyway.

The fix is to hold each collaborator in `ToolServices`, hand it to the factory that builds the tools reading it, and keep it in a field of those tools. Until then a second process-wide writer is last-writer-wins and start-up order matters.
