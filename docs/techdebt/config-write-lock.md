# Config writers read, edit and write the file with no lock between them

**Reason skipped:** the safe write (`hq_core::config::safe_write`) makes each write whole and checked, which is what bricked a phone. Two writers racing still lose one edit, and nothing has been seen to race.
**Date:** 2026-12-03
**Where:** `crates/hq-core/src/config/mod.rs` (`save_patch_to_path`, `set_key`), `crates/hq-core/src/config/model_switch.rs`, `crates/hq-cli/src/commands/copilot.rs`
**Remove when:** two writers are seen to run together (a web settings save during a model pick), or a lock file is cheap to add beside `safe_write`.

Each writer reads the file, changes it and writes it back. The last to finish wins, and the other's change is gone (the earlier file is still in `config.yaml.bak-prev`). The line editors (`set_key`, the model picker) also match text, not YAML, so they can pick the wrong line; the safe write now refuses a result that does not load, but one that loads with the wrong value goes through.
