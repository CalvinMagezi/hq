# The brain-meter cap matches an agent's base program only

**Reason skipped:** a profile that routes another program through the same Copilot or OpenCode Go account (Hermes on the Copilot seat, a wrapper command) is not seen as sharing the meter (the guard reads the kind of program the agent or profile runs), and a declared meter field on profiles was out of scope for the cap.
**Date:** 2026-12-17
**Where:** `crates/hq-tools/src/harness_session/brain_guard.rs` (`harness_meter`)
**Remove when:** a profile can declare the subscription it spends from and `harness_meter` reads it.

The edge coding worker (`harness_session/edge`) also starts outside `launch_session` and is not capped.
