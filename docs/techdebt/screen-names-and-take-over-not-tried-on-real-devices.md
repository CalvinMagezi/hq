# Pressing by name and taking over have not met a real Mac or phone

**Where:** `crates/hq-screen/src/mac_ax.rs`, `takeover.rs`, `phone_ui.rs`, `phone.rs`,
`apps/android/app/src/main/kotlin/example/hq/spike/screen/`.

**Date:** 2026-12-26

**Reason skipped:** no Mac, Android device or emulator in the build environment. The Mac code is
compiled for `aarch64-apple-darwin` and has never run.

What is owed:

- On a Mac: the fallback for "which app is in front" (the owner of the front window), the second read of a page a browser
  had not built yet, and that `AXPress` on a button that opens a dialog presses once. Added 2026-12-27.
- On a Mac: what Safari and Chrome list on a sign-in page, whether `AXPress` presses web buttons,
  whether filling a web field (click, select all, type) is taken by the page, and how long a read of
  a busy window takes. Whether a pointer left by HQ reads back within 4 points.
- On the phone: that the one-pixel window is told of touches, that HQ's own gestures do not count,
  and what Chrome lists.
- Over `adb`: `uiautomator dump`, and clearing a field before typing into it.
- A phone on a computer's `adb` does not notice its own user's touch.
- Linux computers cannot list names (AT-SPI is not read).
