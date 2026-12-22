# Battery health, cycles and swap are parsed from sample text, not a real Mac or laptop

**Reason skipped:** the parsers for `ioreg`, `pmset`, `sysctl vm.swapusage`, `/proc/meminfo` and the battery folder are unit tested on sample text written from the documented shapes. No real Mac or Linux laptop has run them from this session.
**Date:** 2026-12-22
**Where:** `crates/hq-host/src/facts.rs` (`parse_ioreg_battery`, `parse_pmset_batt`, `parse_swapusage`, `parse_meminfo_swap`, `SysfsExtras`)
**Remove when:** on the Mac, `hq machines look` shows a capacity near what System Settings gives for Battery Health, a cycle count that matches, minutes left only when unplugged, and swap that matches Activity Monitor; and on a Linux laptop the same where the kernel gives the files.
