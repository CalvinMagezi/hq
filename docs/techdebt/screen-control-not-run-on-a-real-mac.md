# Screen control has not run on a real Mac, or been compiled into the phone app by hand

**Reason skipped:** the thread that built it had Linux only, with no Mac and no Android SDK.
**Date:** 2026-12-24
**Where:** `crates/hq-screen/src/mac.rs`, `apps/android/app/src/main/java`
**Remove when:** a look, a click and typed text have worked on a Mac, and the phone's Computer screens row has opened the page on a real phone.

The macOS code passes clippy for `aarch64-apple-darwin` and has never executed. Things to check
first: whether the permissions survive a release update, Retina coordinates on a second display,
and what a locked screen returns. The Linux path was run against a virtual X server, not a real
desktop session.
