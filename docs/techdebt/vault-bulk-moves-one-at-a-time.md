# A bulk note move reads the whole vault once or twice for every note

**Reason skipped:** each note goes through `vault_move`, so links, search, topics and provenance behave as for a single move. A batch planner would have to repeat all of that.
**Date:** 2026-12-22
**Where:** `crates/hq-tools/src/vault_bulk.rs`, `crates/hq-vault/src/reorg.rs`
**Remove when:** a bulk move plans its link rewrites once (`relink::plan_moves` already takes many moves) and records the same provenance.

A move of a few dozen notes is quick. A move of several hundred in a large vault can take longer than a client waits for one call. The batch keeps going and saves what it did after each note, so it can still be undone. Trash, tag and front matter batches do not read the whole vault.
