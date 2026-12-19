# The phone's eager set is not yet the default off the phone

**Reason skipped:** the audit asked for the phone's small eager set as the default everywhere. Off the phone the chat keeps the eager set plus the file and shell tools (`Trait::CapabilityFloor`), and the MCP server shows its two gateway tools. Narrowing the typed chat on a computer to the phone set would move shell and file tools behind a search step on every turn, and no measurement says what that costs a coding turn. The phone budget test and the eager-bytes report make the phone side visible; the other side was left as it is.
**Date:** 2026-12-19
**Where:** `crates/hq-agent/src/builder/tools.rs` (`keep_eager_only` with `EagerPhone` and `CapabilityFloor`), `crates/hq-tool-catalogue/tests/budget.rs`.
**Remove when:** a measured run of real coding turns shows the floor tools can be loaded on demand without more rounds, or the owner says the computer chat should send the phone set.
