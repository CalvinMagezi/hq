# What leaves this machine, and folder rules

HQ keeps the vault on your machine, but a model that answers you has to be sent what it reads.
This page says how to see what was sent, how to keep a folder from a provider, and where that
stops.

## See what left

- Ask HQ "what left my machine this week", or call the `egress_report` tool.
- On the command line: `hq egress`, `hq egress --since 30d`, `hq egress --folder Clients`.

The report has model calls per provider (from the spend ledger), the number of notes from each
folder that went to each provider or outside agent, the number held back, and the rules in force.
`--folder` lists the notes under it.

The note rows live in the agent ledger (`hq_ledger`, kinds `sent` and `withheld`). A row holds the
note's path, the destination, the tool and the time, never any text from the note. A repeat of the
same read within an hour is not written again (a pinned note: within a day). `trace` shows these
rows only when you ask for one of those two kinds.

## Keep a folder from a provider

There are no rules until you add one. Each rule is one line in `egress.rules`:

```yaml
egress:
  rules:
    - "Finances = copilot"
    - "Family"                      # no names: models on this machine only
    - "Clients/Acme = anthropic, openai"
```

From chat, ask HQ to set `egress.rules`; it shows a card first.

- A folder is matched whatever its case, and `Finances` also matches `Notebooks/Finances`.
- The longest matching folder wins. Of two equal ones, the later line wins.
- `local` is always allowed: a model on this machine sends nothing.
- A provider is named as `copilot`, `anthropic`, `openai`, `google`, `openrouter`, `kimi` and so
  on, or by the backend's own name in your config, or by its host name.
- An outside agent is named by the vendor behind it (Claude Code and claude.ai are `anthropic`,
  ChatGPT and Codex are `openai`) or by its own key's id. A claude.ai or ChatGPT connector's name
  comes from its sign-in. Any other client's name is its own word, so treat that part as a
  statement of intent and not as proof.

## What a rule does

- A read that names a ruled note or folder does not run, and the reply says why.
- A search or list result has the ruled notes cut out of it, with the reason in their place.
- A pinned note under a rule is left out of the chat's standing instructions.
- A chat whose model chain includes a provider the rule does not name counts as that provider, so
  a fallback model never receives what the first one was allowed to read.
- After a chat has read a ruled note, HQ does not ask a second model for advice and does not
  capture that chat into memory.
- The remote note embedder skips ruled notes.

## What it does not cover

A rule is applied by HQ's own note tools. It is not a sandbox.

- The shell, and helpers that open files on their own computer, can read anything the machine
  lets them read.
- Words already in a chat stay in it. Switch to a model a folder does not allow and the next
  request still carries what was read earlier.
- Facts HQ remembered before the rule existed, and the identity and memory notes it always
  carries.
- A message or a web search that quotes a note.
- The task text a sub-agent or helper is handed.
- Background jobs other than note embedding and tagging. A goal's notes lookup (`docs/GOALS.md`)
  reads no note that has a rule.

For a folder that must never leave, keep it out of the vault HQ reads, or use `local_only`.

## Notes marked private

A note with `audience: private` in its front matter is held back from every read an outside agent
makes through the gateway: search, `find`, recent, lists and context packets. The caller is told
how many notes were held back, never which. A call that gives the note's exact path (`path`, or a
packet's `refs`) still reads it, because that is the owner naming it. HQ's own chat is not an
outside agent and sees them. A note is checked by the file on disk, so changing the property takes
effect on the next call.
