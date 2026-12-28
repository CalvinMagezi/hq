# Lock, sleep and the unlock record have not been read on a real Mac

**Reason skipped:** the Mac code is type-checked and compiled in CI only. The `pmset -g` reader is tested against sample text, and no Mac has answered a status or recorded an unlock.
**Date:** 2026-12-27
**Where:** `crates/hq-host/src/screen_state.rs`, `crates/hq-screen/src/mac.rs` (`idle_secs`), `crates/hq-screen/src/run.rs`
**Remove when:** on a MacBook with the new build, the Screen page says it is locked while its lock screen shows and not after; says it is on battery with the right percent once the charger is out; with a one minute sleep timer and nothing holding it awake, says it is about to sleep shortly before it does; and an Unlock tapped on the phone is listed with the right time and device.

Known gaps: a Linux or Windows computer does not say whether it is locked, and only a Mac says when it will sleep. Whether `powerd` is the only holder a lit display adds on Apple Silicon is read from how `pmset` usually prints, not measured.
