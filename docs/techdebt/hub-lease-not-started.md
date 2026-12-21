# The hub lease loop is not started by any command

**Reason skipped:** the first slice is the rules, the fence and the record, tested with simulated
devices. The bridge service (`crates/hq-bridge/src/lease.rs`) and the edge voter exist; what is missing is
a config section and the call that starts the loop. Starting it before the hosts are updated would make
older hosts refuse `_hq_term`.
**Date:** 2026-12-20
**Where:** `crates/hq-lease/src/driver.rs`, `crates/hq-bridge/src/lease.rs`, `crates/hq-tools/src/agent_host/hub_term.rs`
**Remove when:** `hq bridge run` (or the daemon) spawns `hq_lease::driver::spawn` from config, and a
host without term support is reported by `host.status` before the lease is turned on.

Also open here: an order with no term is not fenced (a leader on an old build), the Android
`HubService.java` and `HubConfig.java` do not read the role yet, and `instance_lock.rs` still means
only "one daemon per vault".

The follower's watch (`crates/hq-cli/src/commands/bridge_watch.rs`) uses `Tiebreak::None` and never takes over by itself: a silent hub is a question to the owner after 3 minutes. Asking the Mac or the edge as a tie-breaker, and the "take over by itself" switch, wait for this loop.
