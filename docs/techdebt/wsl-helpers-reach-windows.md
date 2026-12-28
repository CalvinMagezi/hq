# Sandboxed coding helpers in WSL2 can probably reach Windows itself

**Reason skipped:** found while adding Windows screen control, not caused by it, and not tested on a
real PC. Closing it changes the sandbox, which deserves its own change.
**Date:** 2026-12-27
**Where:** `crates/hq-sandbox/`

WSL interop lets a Linux process start Windows programs, and `/mnt/c` is the owner's Windows disk. A
helper under the `open` profile can likely do both, which steps outside its sandbox: it could take its
own screenshots with PowerShell, or replace `hq-screen.exe` or add a startup entry. To check on a real
PC: run `cmd.exe /c ver` from a sandboxed pane. The fix is to hide the interop sockets (`/run/WSL`)
and make `/mnt/*` read-only or hidden inside the sandbox.
