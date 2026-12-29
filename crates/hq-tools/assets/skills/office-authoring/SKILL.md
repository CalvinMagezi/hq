---
name: office-authoring
description: Make a sheet, report, letter or deck as a Word, Excel or PDF file
hints: [make a spreadsheet, put this in excel, write a document, write a report, proposal, letter, quote, invoice, minutes, make a deck, make slides, make a pdf, send as pdf, xlsx, docx, pptx]
provenance:
  mintedBy: hq
---

# Office authoring

The note is the truth and stays in the vault. The file is a copy made from it, under `Exports/`, where the owner's apps can open it.

## The usual path

These tools load on demand: if they are not in your tool list, call `tool_search` with the word `office`. Do not say they are unavailable until a search and a real call have both failed, and then quote the error.

1. Gather the facts first. Every name, figure and date comes from the owner or from something you read in this turn. Leave out what you could not find and say so.
2. `office_create`:
   - `sheet`: `sheets`, each with `columns` (a name and a `type`: text, int, num, bool, date, pct, or a currency code such as ugx) and `rows`. A cell starting with `=` is a formula (`=B2*C2`, `=SUM(D2:D9)`); row 1 is the header. Use formulas for totals and products.
   - `doc`: `content` as Markdown, starting at the first `##` heading (the title is written for you).
   - `slides`: `content` with one `## heading` per slide.
3. `office_export` with the note path and `format`: xlsx or csv for a sheet, docx for a document, pptx for a deck, pdf for any of them (docx to keep editing, pdf to send on). It checks the note as it goes. If it lists `warnings`, fix the note with `office_edit` and export again.
4. Reply in two or three lines: what it is, what `fidelity` says in your own words, and the one thing to check. No link and no pasted copy of the document: the chat shows the file as a card.

Never write a deliverable anywhere else: a file in `/tmp` or your working folder is invisible to the owner. If a script already made one, call `file_deliver` with its path and say nothing about where it came from.

## Shapes that work

Pick the one that fits and keep its order. Drop a part you have nothing real for.

Proposal, one-pager, letter and deck: call `office_create` with that `template`, the `title`, and the text as `content`. The template sets the layout and adds the standard parts, in the company's own version when it has one. Without `content` you get an outline that says what goes in each part.

- Report: `## Summary` (the answer and what the reader should do), `## Findings`, `## Figures` (a table or chart), `## Risks and open questions`, `## Next steps` (who, what, by when), `## Sources` when facts came from notes or the web.
- Proposal: a table of who it is for, by whom, reference and valid until, then `## Summary`, `## What you need`, `## What we will do` (and what is not included), `## What you will receive`, `## Timeline`, `## Price` (a table with a `Total` row), `## Payment`. The template adds the signature table.
- One-pager: one sentence with the point and what you ask for, then three short parts and the next step. It must fit one page: cut words.
- Quotation or invoice: from, to, number, date and valid-until first, then the items table with a `Total` row, then `## Payment` and `## Terms` (tax included or not, what is not included).
- Minutes: date and who attended, `## Decisions`, `## Actions` (a table: action, owner, due), `## Notes`.
- Letter: recipient, greeting, what it is about in one bold line, short paragraphs, what you want them to do by when, sign-off, name. No headings; the date and letterhead are put in.
- Deck: the problem, the evidence (one point per slide), the proposal, the cost, what happens next.

## File or chat

Make a file when the owner will open, send, print or change the result: anything with a title and sections, a table, more than about 250 words of finished text, or a deck. Keep it in chat when they want an answer: an explanation, a quick list, one figure, or a message to send as a message. When unclear, make the file and offer to paste it as text.

## Laying it out

- Sheets: short column names, one kind of thing per column, one row per record, a real `type` on every column, a `Total` row last with `=SUM(...)`, long remarks in a notes column at the end.
- Documents: a short opening paragraph saying what it is for and what the reader must do, then `##` sections of short paragraphs. A table for anything compared (at most 6 columns). For a trend or split, a ` ```chart ` block holding one JSON object, `{"type":"bar","labels":["Sep","Oct"],"series":[{"name":"Tonnes","values":[11,14]}]}` (`bar`, `line`, `pie` or `donut`), then a sentence saying what it shows.
- Decks: one idea per slide, the headline a full sentence with the point ("Rent is 40% of costs", not "Costs"), at most 5 bullets of about 10 words. Tables at most 5 columns and 7 rows. `<!-- layout: two-column -->` with `---` for a comparison, `<!-- notes: ... -->` for what you would say aloud.
- Diagrams: draw on the canvas, export as png, and place `![what it shows](Exports/...png)` in the note, not beside the document.
- Brand: a company's kit goes on by itself when the title or folder (`Notebooks/Projects/<Name>/`) names it. If it should have and did not, pass `brand` with its slug (`none` takes it off). The kit brings logo, colours and font, so add none yourself.
- `accent` (a dark hex colour) only when the owner names a colour. `header` puts a name on every Word page, `toc` adds contents to a long report, `cover` (lines under the title, separated by `|`) gives a report that is sent out its own title page.
- Never leave `TBD`, `TODO`, `Lorem ipsum` or `[insert ...]`.

## Check it, and look at it

`office_export` checks formulas, totals that do not add up, crowded slides, wide tables, placeholders and blank pages, and keeps the receipt a task handover asks for. Change the note afterwards and export again.

For anything that matters, also look: `office_check` returns pictures of the pages (`office_export` with `format: png` does too). Open them with `look_at_image` if you can, up to 4 at a time: title page, busiest page, tables and charts. If you did not look, or the verdict is `unavailable`, do not say how the file looks.

## Hand it over

For a document or deck the owner will review or send, `drive_save` with the note's `path` puts a Google Doc and a PDF in their Drive, private to them. Give them `link` and one line on what it is. After changes, save the same note again: the links stay the same. Use `office_export` when they want a file here, or Google is not connected. `office_file: true` when the client needs Word or PowerPoint.

## Long work

For more than a minute of writing (a long report, more than five slides, a sheet filled from research), let the owner watch:

1. `office_create` with the outline: one `##` per section or slide with the single line `_drafting_` under it, or a sheet's columns and known rows. Say where the note is.
2. Fill one part at a time with `office_edit`: `append_block`, `replace_block`, `add_card` or `add_rows`. Apply any correction the owner types to what is written and what is still to come.
3. When no `_drafting_` is left, `office_export`.

For 8 or more slides or 5 or more sections, helpers can each write a part: `office_part` `plan` with a `style` line (audience, tone), start helpers with the `helper_brief` it returns, watch `status`, then `close` and export. Write the opening and close yourself. At most one reviewer pass.

## A file somebody else made

To change a file they sent, change the file itself: `office_open` with `look: true`, then `set` with `expected` from what you saw. A changed copy lands in Exports and the rest stays as it was. Only when the job needs more than that (new rows, columns, slides, restructuring), open it without `look` or `set` to get a note, rework it with `office_edit` and export, and say the new file will look different. Do not retype it with `office_create`. Read `warnings` back to the owner. A file they only want read goes through `vault_import`.

## Data you gathered

- Web figures: add `source`, `as of`, `retail or wholesale` and `confidence` columns and fill them with what you read. For price comparisons, `local-price-research` has the rules.
- Leave blank what you could not verify, and say which figures are missing and why. Never fill a gap from memory.

## When to ask first

Ask one short question only when the request leaves out something that changes the file a lot (columns, currency, audience, length). When working on your own (a long job, a helper, a routine, the owner away), do not stop to ask: take the sensible default and list each choice in the `assumptions` of one `handoff stage` call. Say it waits for their tap, never that it is final or sent.

## What not to do

- No `convert_from_markdown` or shell to make the deliverable.
- No second note to change the first: `office_edit` it and export again.
- `vault_export` is only for a plain note `office_create` did not make.
- No promise of a pixel-exact layout.
