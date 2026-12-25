# A machine that does not speak a protocol lets the caller wait instead of saying so

**Reason skipped:** the fix belongs in `noq`, the QUIC library under iroh, not here.
**Date:** 2026-12-25
**Where:** `crates/hq-bridge/src/quantum.rs`, `crates/hq-bridge/src/share.rs`
**Remove when:** `noq` sends its close for a handshake that fails before the path is validated.

With ML-KEM the first message of a handshake takes two packets. When the other machine refuses it (it
has no such protocol), `noq` 1.4.0 closes the connection but sends that close only to a validated
address, which the caller's is not yet, so nothing is sent. The caller waits for its own time limit
where it used to get an answer at once. What a machine lends its
hub was announced once an hour to a hub too old to take it; it now counts as a hub that is away, and is
tried every ten minutes at the most.
