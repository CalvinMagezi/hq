# The Graph resolves a note link by its file name only

**Reason skipped:** the link index keeps the last part of a link's target, so `[[Folder/Plan]]` and
`[[Plan]]` look alike. Resolving every link properly means reading the files, which the Graph
must not do on a phone. `hq_db::vault_graph` takes the note beside the linking one, then the
shortest path, so where two folders hold the same name a line can point at the wrong one.
**Date:** 2027-01-01
**Where:** `crates/hq-db/src/vault_graph.rs`
**Remove when:** the link index keeps a link's whole target, and the Graph reads it.
