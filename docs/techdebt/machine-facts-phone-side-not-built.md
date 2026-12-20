# The phone does not report its own state into the machine registry yet

**Reason skipped:** the Android app is compiled in CI only and this slice could not be run on a phone. The Rust side is done and tested: `hq_tools::machines::record_device_facts` takes the same `MachineFacts` shape a computer's `host.facts` returns (battery, charger, thermal, memory, network, disk), checks and bounds it, and writes the `machines` row.
**Date:** 2026-12-20
**Where:** `crates/hq-tools/src/machines.rs`, `crates/hq-core/src/machine_facts.rs`, Android app (`apps/android`)
**Remove when:** the app fills `MachineFacts` from `BatteryManager`, `StatFs`, `ConnectivityManager` and `PowerManager` and sends it on a route that calls `record_device_facts`.

Two things are open. First, there is no HTTP route that calls `record_device_facts`: a phone that is itself the hub could call the function in process, but a second phone reporting to a hub needs an owner-authenticated route. Second, nothing pushes a reading when a threshold is crossed: a computer is asked on a rhythm (ten minutes, two while a target is missed), because the hub reads through the ssh gate and a host cannot call out. A phone can push on change once its side exists.
