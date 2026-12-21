**Rewriting a note keeps its properties as written.** Every note writer used to write properties back in
a random order, drop the comments in them, and, for `vault_write_note`, drop any property the caller did
not mention (`audience`, `review_by`, `status`). A rewrite now keeps the properties the file had, byte
for byte, in their order with their comments; only a property whose value changed is rewritten, a removed
one goes, and a new one follows the last. `vault_write_note` keeps unmentioned properties (remove one
with `vault_frontmatter_update`), and `vault_read` returns the properties with the first page.
