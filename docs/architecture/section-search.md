# Section search

Search answers with the part of a note that says it, from an index made of the notes.

## The index

`_data/vault.db-sections` is a database of its own beside `vault.db`. It can be deleted at any
time. Its name starts with `vault.db`, so backups and the standby copy leave it behind.

- One row for each heading's text, cut at about 1,500 characters, with the note's title, the
  heading path and the lines, counted as `vault_read` counts them.
- One row for each question under `Answers these questions` and each entry of the `answers:`
  property.
- One vector for each row, one byte a number, when the machine embeds notes itself.

The daemon task `section-index` makes it on the charger and never while the machine is hot. After
that, changed notes are indexed by the task or by the next search (up to 50 at a time). Until the
first build finishes, searches answer from whole notes as before.

## Ranking

Any word of the query may match. Sections, listed questions and closeness in meaning are ranked
apart and merged by place, and each note is answered once, with its best section. Meaning comes
from section vectors once nearly all sections have one, and from whole-note vectors until then.

Each answer says how good it is: `strong`, `weak` or `none`, from the share of the query's words
the first hits hold. A hit found by meaning alone is `none`.

A `vault_search` hit also says who wrote the note as it now reads (`by`), when a record says.
