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

- Report: `## Summary` (the answer and what the reader should do, 3 to 5 lines), `## What happened` or `## Findings`, `## Figures` (a table or chart), `## Risks and open questions`, `## Next steps` (who, what, by when), `## Sources` when the facts came from notes or the web.
- Proposal: `## The need`, `## What we will do`, `## Timeline`, `## Cost` (a table with a `Total` row), `## Why us`, `## Next step`. Use `cover`.
- Quotation or invoice: from, to, number, date and valid-until in the first lines, then the items table with a `Total` row, then `## Payment` and `## Terms` (tax included or not, what is not included).
- Minutes: date and who attended, `## Decisions`, `## Actions` (a table: action, owner, due), `## Notes`.
- Letter: date, recipient, one line saying what it is about, short paragraphs, what you want them to do, sign-off.
- Deck: the problem, the evidence (one point per slide), the proposal, the cost, what happens next.

## File or chat

Make a file when the owner will open, send, print or change the result: anything with a title and sections, a table, more than about 250 words of finished text, or a deck. Keep it in chat when they want an answer: an explanation, a quick list, one figure, or a message to send as a message. When unclear, make the file and offer to paste it as text.

## Build it where the owner can watch

For anything that takes more than a minute to write (a long report, a deck of more than five slides, a sheet you are filling from research), do not disappear and come back with the finished file. Make the note first, with the outline, and fill it in:

1. `office_create` straight away with the title and the outline: one `##` heading per section (or one `##` per slide) with the single line `_drafting_` under each, or, for a sheet, the columns and the first rows you already know. Tell the owner in one line that the note is open and where it is.
2. Write each section as soon as you have it: `office_edit` with `append_block` (a document section, at the end, no need to read the note first), `add_card` (a slide) or `add_rows` (a sheet), or `replace_block` on a `_drafting_` section. The owner's open page updates as each one lands, so a wrong table layout or an off slide is caught after one section, not after the whole export.
3. If the owner types a correction while you work ("use UGX", "skip section 4", "add Airtel Money too"), it reaches you at your next step. Apply it to the sections still to write and to the ones already written, and say in your next line that you did.
4. When the last section is in, no `_drafting_` may be left (the check names each one): then `office_export`.

A short file (one page, a small table) needs none of this: write it in one call.

## A big document with helpers

When a document or deck is long enough that one writer is the slow part (a deck of 8 or more slides, a report of 5 or more sections), split it instead of writing it all yourself:

1. Make the note with the outline (`_drafting_` under each `##`), as above.
2. `office_part` action `plan` with a `style` of one or two sentences (audience, tone, accent colour). It returns a `helper_brief`.
3. Start one helper per part to write, or fewer, with `helper_brief` at the start of its prompt. Each helper claims one part, sees only that part and the style, writes it and says done. Parts are named by their heading, so nobody shifts anybody else's place. Write the intro, the opening and the closing slide yourself with `office_edit` `part` and `replace_part`.
4. `office_part` `status` shows who holds what. A part nobody finishes frees itself after 30 minutes; `release` it sooner. If you edit a part a helper holds, the helper's write is refused and it re-reads: nothing is lost.
5. When every part is written, `office_part` `close`, then `office_export` as usual. One reviewer pass at most: name the note in the task of one reviewer helper, which writes its critique with `context_note_write`; apply the points that are right yourself.

For one short part or a small edit, do it yourself: a helper costs more than it saves.

## Making it look finished

Write the note the way a careful designer would lay it out. The writers do the colour, fonts, spacing and widths; the structure is yours.

- Sheets: one header row of short names, one kind of thing per column, one row per record. Give every column its real `type` (a currency code for money, `pct` for rates, `date` for dates) so figures are right-aligned and formatted. Put a `Total` row last with `=SUM(...)` formulas. Name the sheet for what it holds. Keep text columns short: put long remarks in a notes column at the end.
- Documents: the title is written for you, so start the content at the first `##` heading, never a `#` title of your own. A short opening paragraph says what the document is for and the one thing the reader must do or decide. Use `##` sections of a few short paragraphs, a table for anything compared across the same columns (at most 6 columns), and a ` ```chart ` block for a trend or a split, whose body is one JSON object such as `{"type":"bar","labels":["Sep","Oct"],"series":[{"name":"Tonnes","values":[11,14]}]}` (`bar`, `line`, `pie` or `donut`), with a one-line sentence after it saying what it shows. No section is a single huge paragraph.
- A picture helps: when a process, a layout or how parts connect is the point, draw it on the canvas, export it as png and put `![what it shows](Exports/...png)` in the note where it belongs. A diagram handed over beside the document is one the reader may never open.
- Decks: one idea per slide, the headline a full sentence that states the point ("Rent is 40% of costs", not "Costs"). At most 5 bullets of about 10 words each. Put a number, a table (at most 5 columns and 7 rows) or a chart on the slide that argues it. Use `<!-- layout: two-column -->` with `---` for a comparison. Put what you would say aloud in `<!-- notes: ... -->`, not on the slide. End with a slide that says what happens next.
- Brand: a kit is put on by itself when the title or the folder (`Notebooks/Projects/<Name>/`) names its company, and the result says so. When the document is plainly for a company and the result shows no brand, pass `brand` with its slug to `office_create` (or to `office_export` for a note that exists). The files then carry its logo, colours and font, so do not add a logo or the company name yourself, and leave `accent` out. Read the `warnings`: they say when a logo or font is missing. `brand: "none"` takes a brand off again.
- Colour only: when they name a colour, or a company with no kit, pass `accent` as a dark hex colour. It colours the headings, table headers and bars in the Word, Excel, PowerPoint and PDF files at once. Use `header` for the company name on every Word page and `toc` for a table of contents on a long report. Use `cover` (the lines under the title, separated by `|`, such as `Prepared for the schools programme | December 2026`) for a proposal or report that is sent out: the title gets a page of its own in the Word file and the PDF. Not for a one page note. Never set `accent` unless the owner named a colour: a brand kit or the house blue is already right.
- Never leave `TBD`, `TODO`, `Lorem ipsum` or `[insert ...]` in a note you export. Write the real thing or leave it out.

## Check it, and look at it

`office_export` runs the check for you (formulas, totals that do not add up, crowded slides, wide tables, placeholders, blank pages) and keeps the receipt that handing a task over asks for. `checked: true` means nothing was found. Change the note afterwards and export again.

For anything that matters, look as well: `office_check` draws the pages and returns pictures of them (`office_export` with `format: png` does the same for one note). If you can see pictures (`look_at_image` in chat, up to 4 at a time), check the title page, the busiest page, any table and any chart. If you did not look, do not say how the file looks. If the verdict is `unavailable`, say only the formulas and wording were checked.

A deck sent as `pdf` is one landscape page per slide, so it can go to a client as it is. `pptx` is for a deck the owner will keep editing.

## A file somebody else made

**To change a file they sent, change the file itself**: `office_open` with `look: true` shows its cells or numbered paragraphs, then `set` writes a changed copy to Exports and everything else in it stays as it was. Excel: `[{"cell": "B7", "value": 12, "expected": 10}]`. Word and PowerPoint: `[{"paragraph": 4, "text": "..."}]`, `[{"find": "2025", "replace": "2026", "all": true}]`, `[{"after": 9, "text": "Another bullet"}]`; the tool's `set` also says how to take a paragraph out. Pass `expected` from what you just saw. Keep new slide text about as long as the old so it still fits its box. Read `warnings` back to them. Use the note route below only when the job needs more than this (new table rows or columns, new slides, restructuring), and tell them the new file will look different.

An .xlsx, .csv, .tsv, .docx or .pptx the owner uploaded or was sent (it sits in the vault, often under `_media/`) is opened with `office_open`, which makes a note you can change with `office_edit`, then `office_export` sends the changed file back. Do not retype it with `office_create`. A CSV or TSV (a bank or mobile-money statement, say) becomes one typed sheet whose number and date columns export as real numbers and dates. A workbook keeps its formulas and tabs, and its charts when each series reads one column of cells under the header row (they become `plot` blocks over those cells); a Word file keeps headings, lists, tables, bold and italic; a deck becomes one card per slide with its speaker notes. Still pictures (png, jpeg, gif, webp) in a Word file or deck stay where they sat. Bar, line, area, pie, donut and scatter charts in a Word file or deck come across as `chart` blocks holding the data only (HQ draws them again in its own look, so colours and fonts change); other chart kinds, other picture types and cell formatting do not: read `warnings`, and tell the owner what the new file will lack before you hand it over. The original is never changed, so the owner can always go back to it. A file the owner only wants read goes through `vault_import`.

## Data you gathered

- When the figures come from the web, add a `source` column, an `as of` date column, a `retail or wholesale` column and a `confidence` column to every row, and fill them with what you actually read. For price comparisons, `local-price-research` has the rules.
- Write a blank where you could not verify a figure. Never fill a gap with a guess or a number from memory.
- Say in your reply which figures are missing and why.

## When to ask first

Ask one short question before you start when the request leaves out something that changes the file a lot: how many rows or slides, which columns, which currency, who the audience is. A small request does not need a question: make it, and offer to change it.

When you are working on your own (a long job, a helper, a routine, the owner is away), never stop to ask. Take the sensible default, keep going, and list each choice you made in the `assumptions` of one `handoff stage` call on the finished note. The owner corrects one line at review time instead of answering five questions mid-run. Say it is waiting for their tap, never that it is final or sent.

## What not to do

- Do not use `convert_from_markdown` or a shell to make the deliverable. They are for other jobs.
- Do not make a second note when the owner asks you to change the first: `office_edit` it, then export again.
- `vault_export` is only for a plain note that `office_create` did not make.
- Do not promise a pixel-exact layout, and do not say the file looks good unless you looked at its pictures.
