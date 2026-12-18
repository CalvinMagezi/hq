# The phone hub's charging state is read from sysfs and never checked on a real phone

**Reason skipped:** the build session is a Linux container; Android may refuse an app the battery files, and no A32 was available.
**Date:** 2026-12-18
**Where:** `crates/hq-tools/src/night.rs` (`read_power`, `power_of`)
**Remove when:** the night read has been seen on the real phone hub, and either the sysfs read works there or the phone app reports its own charging state to the hub.

When the hub runs as an Android build, the night read reads `/sys/class/power_supply/*/status`. If Android denies the read, the line
says HQ cannot tell whether the phone is charging and asks for a charger, which is the safe wording. Do not trust a green hub line
until it has shown "on a charger" on the device.
