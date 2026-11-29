# The backup phrase Argon2 cost is a guess until the phone spike measures it

**Reason skipped:** the spike S2 (does Argon2id at 64 MiB and 3 passes finish in about 3 seconds on a mid-range phone without being killed for memory) has not been run, and the cost cannot be tested on a phone from a laptop.
**Date:** 2026-11-29
**Where:** `crates/hq-backup/src/phrase.rs` (`PHRASE_COST_V1`), `docs/BACKUP.md` ("Backup words")
**Remove when:** S2 has been run and `PHRASE_COST_V1` is either confirmed or changed, and this file is deleted in the same change, before any release that calls `Secret::from_phrase`.

The cost is part of the derivation: once a phrase has been used to seal a backup, changing it makes
that phrase open nothing. So it must be settled while nothing calls it. Today nothing does (the
library has no caller; no command prints or accepts words). If S2 says 32 MiB, change the constant
and the expected key in `phrase::tests::known_answer_v1` together. If S2 fails outright, the plan
needs a different scheme, not a tweak.
