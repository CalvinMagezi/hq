# The night read cannot see another computer's keep-awake setting

**Reason skipped:** `agent_host.keep_awake` lives in the computer's own config, and the host's status answer carries no field for it. Adding one changes the host protocol, which the keep-awake hold slice is already touching.
**Date:** 2026-12-18
**Where:** `crates/hq-tools/src/night.rs` (`host_fact`), `crates/hq-core/src/night.rs` (`awake_line`)
**Remove when:** the host's status answer reports whether it is held awake, and `host_fact` reads it for every computer.

`night_ready` and the evening brief's "Night check" row read keep-awake only for this machine's own host. For any other computer
the line says HQ cannot see whether it stays awake, and marks it "watch". That is honest but constant: on a setup where the
hub is a phone and the helpers run on a Mac, the line never clears on its own. Once the host reports the setting, `HostFact.keep_awake`
is `Some` for every computer and the line clears when it is on.
