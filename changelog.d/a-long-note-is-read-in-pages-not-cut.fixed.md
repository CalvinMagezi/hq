**A long note is read in pages, not with its middle cut out.** The connector cuts any tool result over
about 14,000 bytes, and `vault_read` used to return up to 40,000, so a 60 KB brief came back with its
middle missing and nothing to say so. A page is now kept under 12 KB, with `more` and `next_start_line`
(and `next_start_col` for a single line longer than a page) to go on from, and the first page carries
the note's properties so a read, change and write sees them.
