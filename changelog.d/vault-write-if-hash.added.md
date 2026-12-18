**Two agents can no longer silently overwrite the same note.** `vault_read` now returns a
`content_hash`, and a write or section patch that sends it back as `if_hash` is refused, with nothing
changed, if the note changed in between. The refusal carries the current hash so the agent can read
again, merge and retry. `if_hash: "none"` means create only. Without `if_hash` writes behave as before.
