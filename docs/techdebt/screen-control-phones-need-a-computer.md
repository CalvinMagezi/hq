# Phone screens go through a computer's adb and have not met a real phone

**Where:** `crates/hq-screen/src/phone.rs`, `crates/hq-host/src/screen_phone.rs`.

**Date:** 2026-12-25

**Reason skipped:** no Android device or emulator in the build environment, and the on-device route
(an accessibility service in the HQ app) is a separate piece of work.

What is owed:

- Try it on a real phone: the size from `dumpsys window displays`, a picture turned sideways, long
  press, drag, scroll distance and the deny check against real focus lines.
- A double tap is two `adb` calls and may be too slow to count as one.
- Each look costs three `adb` calls (wake, size, picture).
- An accessibility service in the HQ app would control the phone with no computer next to it.
