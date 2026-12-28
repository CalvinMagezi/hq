# The vault, looked up for each message

When the owner types a message in HQ's own chat, HQ looks in the section index before the model
answers, and adds up to three sections that strongly match to the per-turn note, beside what it
remembers. The system prompt does not change, so it stays cached. No model chooses the sections.

| Rule | Value |
|------|-------|
| Sections | At most 3, about 4,800 characters in all |
| Match | Only `strong` (see `section-search.md`) |
| Time | Past 150 ms the message goes without |
| Repeats | A note is shown once in a session |

Not looked up: a chat marked Private or a message sent off the record, work HQ sets itself
(watches, detached jobs), outside callers, and a message of under two words.

Not shown: a note marked `audience: private`, a note in an owner-only folder, a replaced note, and a
note the folder rules keep from the model the chat runs on. A search still finds the first two.

## What it does to approvals

A section from a note that holds anything but the owner's own words counts as a vault search the
model ran: the chat has read outside text, and what leaves HQ or runs commands may ask first.

Turn it off with `daemon.vault_lookup: false` in `~/.hq/config.yaml`.
