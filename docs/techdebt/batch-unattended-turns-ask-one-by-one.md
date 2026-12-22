# Turns with nobody in the chat still raise one card per call

**Reason skipped:** a turn HQ starts itself has no approval store. It raises parked cards
(`park_raiser.rs`, up to three a turn) before the gate reaches the batch, so grouping them needs
the raiser to know the calls that follow. The first change covers the chat and the connector,
where the asks the owner sits through come from.
**Date:** 2026-12-22
**Where:** `crates/hq-agent/src/governance/governed_tool.rs` (`unasked_denial`),
`crates/hq-agent/src/governance/park_raiser.rs`
**Remove when:** an unattended turn's calls go on one parked `run_steps` card that the resume turn
runs.
