# The wider helper wall has not been run on a Mac

**Reason skipped:** it was built and tested on Linux with bubblewrap. The macOS rules come from the
same policy and are checked as text, but no Mac was at hand.
**Date:** 2026-12-24
**Where:** `crates/hq-host/src/sandbox/command.rs`, `crates/hq-host/src/git_wall.rs`, `crates/hq-host/src/owner_files.rs`, `crates/hq-host/src/sandbox/logins.rs`, `crates/hq-host/src/browser_logins/seal.rs`, `crates/hq-tools/src/host_fix/left_running.rs`
**Remove when:** each line below was tried on a Mac.

- A look, a build and a `gh pr list` from chat in a work folder.
- A helper started in a new worktree, its files copied in, and the worktree removed.
- A sign-in with a browser login that was saved before this change.
- The allowance bar in the desktop app.
- Stop everything with a program running that a helper started and left.
- `cargo build`, `terraform plan` and `npm install` inside a helper while the login files are hidden.
- A helper given `~/.azure` on a card in the everyday (open) box, then `az account show`.
- A Playwright page check inside a helper while the browsers' folders are hidden.
- An unknown command from chat (`python3 -c 'print(1)'`), which runs sealed off: it answers, cannot write, and cannot open a web address, a serial port or a USB device.
