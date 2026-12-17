# The network hold judges the link from the machine HQ runs on

**Reason skipped:** the host protocol has no "can you reach your provider" call, and running a command on the host for it would put a network tool behind the host's general exec door.
**Date:** 2026-12-17
**Where:** `crates/hq-tools/src/harness_session/network_drop.rs` (`reachable`), `crates/hq-cli/src/commands/start/daemon/tasks_periodic/session_supervisor/network.rs`
**Remove when:** the host answers a small `host.reach` call, so a helper on another computer is judged by that computer's link.

A helper held after a dropped connection is retried once a TCP connection to its lane's provider host
(port 443, nothing sent) has worked from the machine running the HQ daemon for 5 seconds, then 30 seconds,
2 minutes and 5 minutes. When the daemon and the helper share a computer, that is the helper's link. When
the daemon is on a phone hub and the helper on a paired Mac, a Mac whose internet is down but whose bridge
still answers can be retried too early. The retry count still caps the damage: six tries, then the task is
parked and the owner is told.

Two smaller limits: the first sweep that sees the link up only starts the clock (sweeps are a minute
apart), so the first retry comes about a minute after the link returns; and an exited helper with no
readable last screen cannot be recognised as a network drop.
