---
audience: build
order: 120
summary: "Small on-device heads that watch nine of HQ's calls and rules and measure how often they would agree, without acting."
updated: 2026-12-22
---

# Tiny models, shadow only

A tiny head runs on this machine beside a call or rule HQ already has. The two answers are stored side
by side, and `hq tiny report` says how often they matched. **Nothing reads a head's answer to act:**
the call goes on exactly as before. The point is a measured number before any head may take a call
over (the agreement bar per site is in `crates/hq-memory/src/tiny/site.rs`).

Everything stays on the device. The embedding is the static `potion-base-8M` model already used for
search (`hq_memory::local_embed`); the shadow run only starts when that model is already on disk and
never fetches it. A run keeps a hash of the input and its embedding (a few hundred numbers), never
the text; a text site keeps only a word-overlap score. Rows are deleted after
`tiny_models.retention_days` (42).

## The sites

| Site | Compared with | Head |
|------|---------------|------|
| `memory_turn` | the extraction model's importance (0.5 and up is keep) | nearest neighbours |
| `task_placement` | the list a promoted note was filed under, or `new_list` | nearest neighbours |
| `email_triage` | the model's CLASSIFICATION, needs-reply or fyi | nearest neighbours |
| `topic_classify` | the topic the classifier filed a loose chat message under | nearest neighbours |
| `event_triage` | the model's summary of an incoming event | the event's first lines, word overlap |
| `chat_title` | the model's chat title | the question's first words, word overlap |
| `needs_owner` | what you did next after a message HQ wrote on its own | nearest neighbours |
| `session_summary` | the model's summary of an exited helper session | the output's last lines, word overlap |
| `link_summary` | the model's summary of a saved link's page | the page's first words, word overlap |

A site that skips something (`memory_turn` says skip, `email_triage` and `needs_owner` say fyi) is also held to a
stricter bar on those answers (99%), since a wrong skip loses a memory, an email or an alert.

`needs_owner` has no model call to copy: today a rule alerts you when a message starts with
`Needs you:`. Its reference is read off the main chat every half hour: `needs` when your next
message came within an hour and before HQ wrote anything else, `fyi` otherwise, and nothing at all
when you sent no message for 12 hours. Off-the-record messages are never read. This is a proxy:
an unrelated message soon after counts as `needs`, and a question you answer the next morning
counts as `fyi`. Check a head that clears the bar against real judgments before it decides an alert.

`session_summary` only collects when `relay.summarize_session_exits` is on (it is off by default),
and only for sessions that no chat is watching.

## How a label head works

Each run first asks the head, then stores the input as an example, so the head is always scored on
an input it has not seen. It is silent until a site has 20 examples. Five nearest neighbours by
cosine vote, weighted by similarity. The report also prints the score of always guessing the
commonest answer, because a site where nearly every answer is the same can look good by doing
nothing.

## Reading it

```
hq tiny report            # last 14 days, every site
hq tiny report --site memory_turn --days 30
```

A site's verdict is `collecting` until it has 50 answers, then compares agreement with its bar. Two
weeks of real use is the plan before anything is allowed to act.

Settings: `tiny_models.shadow` (default on) and `tiny_models.retention_days` (default 42) in
`~/.hq/config.yaml`.
