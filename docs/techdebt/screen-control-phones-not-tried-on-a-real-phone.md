# Neither phone route has met a real phone

**Where:** `crates/hq-screen/src/phone.rs`, `crates/hq-screen/src/app.rs`,
`apps/android/app/src/main/kotlin/example/hq/spike/screen/`.

**Date:** 2026-12-25

**Reason skipped:** no Android device or emulator in the build environment.

What is owed:

- The app's screen service on a real phone: turning it on past Android's restricted settings, a
  picture with the screen off and on the lock screen, how fast a look is, long press and drag, typing
  into Chrome and into a password field, and the deny check with the shade open or two apps split.
- Over `adb`: the size from `dumpsys window displays`, a picture turned sideways, long press, drag,
  scroll distance and the deny check against real focus lines. A double tap is two calls and may be
  too slow to count as one.
- A phone that HQ does not run on still needs a computer: the app's service only serves the HQ on
  its own phone.
- On Android 11 and 12 typing edits the field's text, so a password field is replaced, not added to.
