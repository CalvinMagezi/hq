# `host_terminal` has not been run on a real Mac

**Reason skipped:** the terminal was tried on Linux, with a real shell, a real ssh session and a stand-in for a device. A Mac differs in three ways that could show: its login shell is zsh, whose prompt may change on every line (HQ then waits for quiet instead of for the prompt), `SSH_AUTH_SOCK` comes from launchd, and a serial port or USB access may raise a macOS permission question for the host program.
**Date:** 2026-12-24
**Where:** `crates/hq-host/src/terminal.rs`, `crates/hq-tools/src/host_terminal/mod.rs` (`wait_quiet`)
**Remove when:** a chat on the phone has opened a terminal on a Mac, gone on to a second computer by ssh and used `adb shell` on a phone plugged into it.
