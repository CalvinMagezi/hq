# Outside agents reading machine state is tested without a real agent

**Reason skipped:** the cards, grants and audit rows are unit tested against a database, but no real Codex, Gemini or claude.ai client has asked, and no card has been tapped on the phone. The `device_state` row on the read profile also waits for the agent-profile change in the gateway thread.
**Date:** 2026-12-21
**Where:** `crates/hq-tools/src/device_state/access.rs`, `crates/hq-db/src/machine_grants.rs`, `crates/hq-web/src/stop_everything.rs`
**Remove when:** an agent key asks "how is the laptop?", the card appears on the phone, approving it lets the next ask through, `hq machines audit` lists both asks, and Stop everything ends the leave.

Both tools are now on the agent profile (`traits/table.rs`, `KeyAgent`), so a real agent can reach them; that is the first thing to try.

Known gaps: the audit rows are not yet mentioned in the morning brief; the card offers one hour only (the card tool has approve and dismiss, nothing between).
