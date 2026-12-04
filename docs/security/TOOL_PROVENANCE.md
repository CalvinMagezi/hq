# Which turn may change HQ itself

HQ has one chat mode. What a turn may do depends on who is behind it and what it has read, never
on a role and never on the words of a message.

## The table

`crates/hq-core/src/self_management.rs` lists every tool that changes HQ itself (the model, task
settings, a skill, a slash command, a watch, a computer, an update) and which kinds of turn do not
have it. The tool list of a chat turn, the web server's per-turn denials, the connector's ask turns
and the approval zones are read from it or checked against it by a test, so a new tool cannot be
added to one list and forgotten in another.

| Turn | Has the tools that change HQ |
|------|------------------------------|
| The owner's own typed turn (web chat, Telegram, Discord, CLI) | Yes, and each change waits for the owner's approval card for exactly that call |
| Automated: a driver turn, a follow-up, a watch | No. A call that reaches one anyway is refused with a reason |
| An outside question (`hq_ask`, the connector) | No |
| A helper HQ started | No |
| A guest or a restricted audience | No |

Taint only tightens this: a chat that read outside text can still ask, and the card says so.

## Telling the model

A turn that lacks these tools gets one line in its per-turn note (not the cached system prompt)
naming what it does not have and why, so it can say what it wanted and the owner can ask for it in
the main chat. The line comes from the table and the kind of turn only, never from what the owner
has used.

## Token cost is not a filter

A message that reads as vault-shaped ships only the core tool schemas and defers the rest behind
`tool_search` (`SessionBuilder::slim_tools`). No tool is removed. The phone edition always does this.
