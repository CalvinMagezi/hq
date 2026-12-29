# The Windows screen program has not met a real PC with WSL2, and does not update itself

**Reason skipped:** no Windows PC to try it on. CI runs the Windows side on a runner's desktop and the
link on Linux, but no runner can run WSL2 with both ends.
**Date:** 2026-12-27
**Where:** `crates/hq-screen/src/link.rs`, `crates/hq-screen/src/bin/hq-screen.rs`, `apps/site/public/install.ps1`
**Remove when:** it has worked on a real PC with WSL2, and the program updates with the host.

- Not tried: Windows reaching the WSL2 loopback port in both networking modes, the `\\wsl.localhost`
  read of the key, the sign-in entry after a restart, scaled and second displays.
- After a release that changes `hq-screen.exe` the owner runs `install.ps1 -Screen` again. The host
  could instead tell an old program to fetch the newer one.
