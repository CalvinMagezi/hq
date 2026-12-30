# The one-command Windows setup has not run start to finish on a real PC

**Reason skipped:** no Windows PC in reach of the change. CI runs the installer's self-test on
Windows PowerShell 5.1 and pwsh, but no runner can run WSL2.
**Date:** 2026-12-30
**Where:** `apps/site/public/install.ps1`, `crates/hq-cli/src/commands/bridge_windows.rs`,
`crates/hq-screen/src/bin/hq-screen.rs`
**Remove when:** a clean Windows PC went from the `-Pair -Screen` line to a paired host that answers,
and the host came back after a restart and sign-in.

- Not tried: the sign-in entry that keeps Linux running (`conhost.exe --headless`), the resume after
  a restart, the picture and clipboard of the pairing code, the screen self test.
- The Windows programs are not code-signed, so another antivirus can hold them.
