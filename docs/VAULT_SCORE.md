---
audience: owner
order: 155
summary: "A weekly score for how well HQ finds the notes that answer your own questions."
updated: 2026-12-27
---
# Vault score

A weekly check of how well HQ finds the note that answers a question. You write the questions and
name the notes that answer them. HQ asks each question the way a connected agent would, and records
where the right note came.

## The question sheet

Keep it at `Exports/Vault-Score/vault-score-questions-<date>.md`. Search leaves `Exports/` out, so
the sheet cannot turn up as an answer to its own questions. The newest sheet by name is used.

Put the questions in one code block, one per line, with tabs between the columns:

| Column | What goes in it |
|---|---|
| id | A short name, such as `Q01` |
| type | Your own label, such as `fact` or `time` |
| question | The question, as you would ask it |
| accepted notes | A piece of the path is enough. `\|` means any of these, `&&` means all of them. `NONE` if your notes hold no answer. `any note changed on or after 2026-01-31, in first place` for a question about what changed |
| keywords | The words the keyword search is asked with |
| recorded places | Optional: four numbers from an earlier run, shown beside the new totals |

A `leave_out` list in the front matter names notes that are never counted as answers, such as a
report that quotes the questions:

```yaml
leave_out:
  - Plans/questions-report
```

## The result

`hq vault score` saves `Exports/Vault-Score/vault-score-result-<date>.md` and prints it. It holds
places and totals only: no question text and no note name.

| Column | Read path |
|---|---|
| A | `vault_search` with the question |
| B | `find` with the question, counting notes only |
| C | `context_packet` with the question as its one query |
| D | `vault_search` in keyword mode with the keywords |

A place is 1 to 5, or 0 when the right note is not in the top five. Where the notes hold no answer,
`-` means the reply did not say so.

## When it runs

The daemon runs it once a week when a sheet exists, and on a phone only while it charges and is not
hot. Turn it off with `daemon.vault_score: false`. It uses no model beyond the on-device search
embeddings and sends nothing anywhere.
