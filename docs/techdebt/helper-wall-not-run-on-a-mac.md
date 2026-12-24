# The wider helper wall has not been used on a real Mac

**Reason skipped:** it was built on Linux with bubblewrap. GitHub's Mac now runs the sandbox, git wall,
command and tool tests on every pull request (`ci.yml`, "Try the helper sandbox for real"), so the
walls themselves are tried there. The lines below need a real Mac with logins, apps and helpers on it.
**Date:** 2026-12-24
**Where:** `crates/hq-host/src/sandbox/command.rs`, `crates/hq-host/src/git_wall.rs`, `crates/hq-host/src/guarded_files.rs`, `crates/hq-host/src/sandbox/logins.rs`, `crates/hq-host/src/browser_logins/seal.rs`, `crates/hq-tools/src/host_fix/left_running.rs`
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
