# The folders an agent key may read but not write are a fixed list

**Reason skipped:** the brief accepted the folders by kind (people, money, family) and the real folder names in the owner's vault are not known to the code. A fixed list in `hq_vault::rel_path::OWNER_ONLY_FOLDERS` (`People`, `Finances`, `Family`, at the vault top or under `Notebooks/`) is safe and does nothing where the folders do not exist.
**Date:** 2026-12-21
**Where:** `crates/hq-vault/src/rel_path.rs`, `crates/hq-mcp/src/gateway.rs` (`touches_owner_only_folder`)
**Remove when:** the list moves into config (a key such as `mcp.agent_read_only_folders`) and the owner has named the real folders, including the client-confidential ones, which the code does not guess.

The gateway has no config handle today, so a config key needs one passed down or the process-wide installers that `tool-services-globals` already lists as debt.
