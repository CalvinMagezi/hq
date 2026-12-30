# The Windows screen program does not update itself

**Reason skipped:** the program is new. CI runs the Windows side on a runner's desktop and the link
on Linux, but no runner can run WSL2 with both ends.
**Date:** 2026-12-27
**Where:** `crates/hq-screen/src/link.rs`, `crates/hq-screen/src/bin/hq-screen.rs`, `apps/site/public/install.ps1`
**Remove when:** the program updates with the host.

- Worked on one real PC (2026-12-30) after an antivirus exception. Not tried: the other WSL2
  networking mode, the sign-in entry after a restart, scaled and second displays.
- After a release that changes `hq-screen.exe` the owner runs `install.ps1 -Screen` again. The host
  could instead tell an old program to fetch the newer one.
