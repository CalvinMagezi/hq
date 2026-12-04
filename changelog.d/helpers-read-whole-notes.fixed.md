**Helpers can read a whole vault note, and are told when they have not.** `context_read` returned a few
paragraphs of at most 1,200 characters and never said so, and a task's brief copied the first 12,000
characters of a named note with a pointer to "the rest" that `context_read` could not give. A helper
critiquing a long note therefore judged a fraction of it. `context_read` now returns pages of the note's
own text (20,000 characters by default, 40,000 at most), and every result says how many characters of
the note it holds, where the next page starts (`next_offset`, null at the end), and lists the note's
headings so a helper can read one section by name. A search or ask excerpt of a longer note is marked
`partial`. The helper guide tells helpers to read until the note is complete, or to say in their task
comment which parts they did not see. Folder and note scope, the rate limit and the audit trail are
unchanged.
