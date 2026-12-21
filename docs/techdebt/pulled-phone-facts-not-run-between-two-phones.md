# Pulling a second phone's facts is tested on loopback only

**Reason skipped:** two real phones are needed, and a cloud session has none. The bridge service is tested with real iroh endpoints on loopback (`crates/hq-bridge/tests/facts.rs`), the recording and name matching are unit tested, and the Android row and wire are compiled and JVM tested in CI.
**Date:** 2026-12-21
**Where:** `crates/hq-cli/src/commands/bridge_facts.rs`, `crates/hq-bridge/src/facts.rs`, `apps/android/app/src/main/kotlin/example/hq/spike/ui/pairing/PairingScreen.kt`
**Remove when:** on the Note 10+ and the A32 both paired, the Note 10+ taps "Let it see how this phone is" for the A32 and "how is the Note 10?" in the A32's chat shows its battery with an age under a minute after `fresh`.

Known gaps: the app's list of devices allowed to see this phone starts empty after a restart (the same limit `bridge.followers` has, `docs/techdebt/hub-follow-not-offered.md`); the bridge asks only while its process runs, so a phone whose bridge is stopped by the system is silent until it comes back.
