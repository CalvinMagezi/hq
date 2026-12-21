# Walk-away keeps all of phone control on the floor

**Reason skipped:** the brief lets walk-away cover phone control below app install and uninstall. `phone_adb` is classified by tool name, not by verb, so covering part of it needs a typed-verb classifier first. Leaving the whole tool on the floor is the safe side of that.
**Date:** 2026-12-20
**Where:** `crates/hq-core/src/charter.rs` (`floor_of_tool`, `phone_adb`)
**Remove when:** `hq_tools::charter::classify_in` reads the verb of a `phone_adb` call and returns work for the harmless ones (look, screen, hotspot) under walk-away.
