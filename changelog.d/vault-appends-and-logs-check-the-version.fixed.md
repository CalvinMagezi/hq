**Appending to a note and changing its properties can name the version you read.** `vault_append_note`
and `vault_frontmatter_update` take `if_hash` like the other note writers and hand back the new
`content_hash`, so two agents working on one note are told when the other got there first instead of
silently interleaving. `vault_log` now writes under the note lock (header and first line in one
write, no line above the header) and records who logged it.
