# The hub lease loop is not started by any command

**Reason skipped:** the first slice is the rules, the fence and the record, tested with simulated
devices. Starting the loop needs the bridge service (`hq/hub-lease/1` between the home devices) and
a config section, which are the next slices; starting it before the hosts are updated would make
older hosts refuse `_hq_term`.
**Date:** 2026-12-20
**Where:** `crates/hq-lease/src/driver.rs`, `crates/hq-tools/src/agent_host/hub_term.rs`
**Remove when:** `hq bridge run` (or the daemon) spawns `hq_lease::driver::spawn` from config, and a
host without term support is reported by `host.status` before the lease is turned on.

Also open here: an order with no term is not fenced (a leader on an old build), the Android
`HubService.java` and `HubConfig.java` do not read the role yet, and `instance_lock.rs` still means
only "one daemon per vault".
