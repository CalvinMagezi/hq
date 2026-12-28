---
name: office-authoring
description: Make a sheet, report, letter or deck as a Word, Excel or PDF file
hints: [make a spreadsheet, put this in excel, write a document, write a report, proposal, letter, quote, invoice, minutes, make a deck, make slides, make a pdf, send as pdf, xlsx, docx, pptx]
provenance:
  mintedBy: hq
---

# Office authoring

You make office files in two steps: write a note, then export it. The note is the truth and stays in the vault. The file is a copy made from it, saved under `Exports/` in the vault, where the owner's apps can open it.

Never write a deliverable anywhere else. A file in a scratch folder, `/tmp` or your own working directory is invisible to the owner. If a script already made a file, call `file_deliver` with its path and say nothing about where it came from.

## File or chat

A file is the default when the result is something the owner will open, send, print or change later: a report, proposal, letter, quote, invoice, minutes, plan, price list, checklist, table of figures, or a deck. That means anything with a title and sections, a table, or more than about 250 words of finished text. Make the file and answer in two or three lines: what it is, the one thing to check, and where it stands. Do not paste the whole document into chat as well.

Keep it in chat when the owner wants an answer, not a document: an explanation, a quick list, one figure, a draft message to send as a message, or anything they asked to see here. When it is unclear, make the file and say that you can paste it as text instead. The pdf export is for something the owner will send on, the docx for something they will still edit.

A .docx, .xlsx or .pptx the owner already has is changed with `office_edit` (see its own description), never rebuilt from scratch.

## The two steps

These tools may not be in your tool list yet: they load on demand. Call `tool_search` with the word `office` first, then use them. Do not tell the owner they are unavailable until a search and a real call have both failed, and then quote the error you got.

1. `office_create` with `kind`:
   - `sheet`: give `sheets`, each with `columns` (a name and a `type`: text, int, num, bool, date, pct, or a currency code such as ugx or usd) and `rows`. A cell that starts with `=` is a formula, written the way a spreadsheet writes it (`=B2*C2`, `=SUM(D2:D9)`). Use formulas for totals and products so the owner can change a number and see the rest follow. Leave a cell blank when you do not know the value.
   - `doc`: give `content` as Markdown. Use headings, short paragraphs and tables.
   - `slides`: give `content` as Markdown with one `## heading` per slide and a few bullets under each.
2. `office_export` with the note path and a `format`: xlsx or csv for a sheet, docx for a document, pptx for a deck, pdf for any of them.

## Build it where the owner can watch

For anything that takes more than a minute to write (a long report, a deck of more than five slides, a sheet you are filling from research), do not disappear and come back with the finished file. Make the note first, with the outline, and fill it in:

1. `office_create` straight away with the title and the outline: one `##` heading per section (or one `##` per slide) with the single line `_drafting_` under each, or, for a sheet, the columns and the first rows you already know. Tell the owner in one line that the note is open and where it is.
2. Write each section as soon as you have it: `office_edit` with `append_block` (a document section, at the end, no need to read the note first), `add_card` (a slide) or `add_rows` (a sheet), or `replace_block` on a `_drafting_` section. The owner's open page updates as each one lands, so a wrong table layout or an off slide is caught after one section, not after the whole export.
3. If the owner types a correction while you work ("use UGX", "skip section 4", "add Airtel Money too"), it reaches you at your next step. Apply it to the sections still to write and to the ones already written, and say in your next line that you did.
4. When the last section is in, no `_drafting_` may be left (the check refuses a note that has one): then `office_check`, then `office_export`.

A short file (one page, a small table) needs none of this: write it in one call.

## A big document with helpers

When a document or deck is long enough that one writer is the slow part (a deck of 8 or more slides, a report of 5 or more sections), split it instead of writing it all yourself:

1. Make the note with the outline (`_drafting_` under each `##`), as above.
2. `office_part` action `plan` with a `style` of one or two sentences (audience, tone, accent colour). It returns a `helper_brief`.
3. Start one helper per part to write, or fewer, with `helper_brief` at the start of its prompt. Each helper claims one part, sees only that part and the style, writes it and says done. Parts are named by their heading, so nobody shifts anybody else's place. Write the intro, the opening and the closing slide yourself with `office_edit` `part` and `replace_part`.
4. `office_part` `status` shows who holds what. A part nobody finishes frees itself after 30 minutes; `release` it sooner. If you edit a part a helper holds, the helper's write is refused and it re-reads: nothing is lost.
5. When every part is written, `office_part` `close`, then `office_check` as usual. One reviewer pass at most: name the note in the task of one reviewer helper, which writes its critique with `context_note_write`; apply the points that are right yourself.

For one short part or a small edit, do it yourself: a helper costs more than it saves.

## Making it look finished

You cannot see the file, so write the note the way a careful designer would lay it out. The writers do the colour, fonts, spacing and widths; the structure is yours.

- Sheets: one header row of short names, one kind of thing per column, one row per record. Give every column its real `type` (a currency code for money, `pct` for rates, `date` for dates) so figures are right-aligned and formatted. Put a `Total` row last with `=SUM(...)` formulas. Name the sheet for what it holds. Keep text columns short: put long remarks in a notes column at the end.
- Documents: the title is written for you, so start the content at the first `##` heading, never a `#` title of your own. A short opening paragraph says what the document is for and the one thing the reader must do or decide. Use `##` sections of a few short paragraphs, a table for anything compared across the same columns (at most 6 columns), and a ` ```chart ` block for a trend or a split, whose body is one JSON object such as `{"type":"bar","labels":["Sep","Oct"],"series":[{"name":"Tonnes","values":[11,14]}]}` (`bar`, `line`, `pie` or `donut`), with a one-line sentence after it saying what it shows. No section is a single huge paragraph.
- A picture helps: when a process, a layout or how parts connect is the point, draw it on the canvas, export it as png and put `![what it shows](Exports/...png)` in the note where it belongs. A diagram handed over beside the document is one the reader may never open.
- Decks: one idea per slide, the headline a full sentence that states the point ("Rent is 40% of costs", not "Costs"). At most 5 bullets of about 10 words each. Put a number, a table (at most 5 columns and 7 rows) or a chart on the slide that argues it. Use `<!-- layout: two-column -->` with `---` for a comparison. Put what you would say aloud in `<!-- notes: ... -->`, not on the slide. End with a slide that says what happens next.
- Brand: a kit is put on by itself when the title or the folder (`Notebooks/Projects/<Name>/`) names its company, and the result says so. When the document is plainly for a company and the result shows no brand, pass `brand` with its slug to `office_create` (or to `office_export` for a note that exists). The files then carry its logo, colours and font, so do not add a logo or the company name yourself, and leave `accent` out. Read the `warnings`: they say when a logo or font is missing. `brand: "none"` takes a brand off again.
- Colour only: when they name a colour, or a company with no kit, pass `accent` as a dark hex colour. It colours the headings, table headers and bars in the Word, Excel, PowerPoint and PDF files at once. Use `header` for the company name on every Word page and `toc` for a table of contents on a long report. Use `cover` (the lines under the title, separated by `|`, such as `Prepared for the schools programme | December 2026`) for a proposal or report that is sent out: the title gets a page of its own in the Word file and the PDF. Not for a one page note. Do not set a colour nobody asked for: the house blue is the default.
- Never leave `TBD`, `TODO`, `Lorem ipsum` or `[insert ...]` in a note you export. Write the real thing or leave it out.

## Look at it (an agent that can read pictures)

`office_export` with `format: png` on a deck, document or sheet draws a picture per slide or page here, with no Office app, and returns them as files. The owner sees them as cards on a phone. If you can see pictures, open them: in chat call `look_at_image` on the returned png paths (up to 4 at a time), and a helper with a file viewer (Claude Code, Codex) can open them directly. Do it for anything that matters, check the title slide, the busiest slide, any table and any chart, fix the note and export again. A warning that says a slide "does not fit" or "needed smaller type" comes from this drawing, so believe it. If a picture does not come back, rely on the warnings and do not describe how the file looks.

A deck sent as `pdf` is one landscape page per slide in the house look, so it can go to a client as it is. `pptx` is for a deck the owner will keep editing.

## Check it before you call it done

An export that wrote a file has proved nothing about the file. After your last edit, and before you tell the owner it is ready or hand a task over for review, call `office_check` with the note path. It calculates every formula and names each `#DIV/0!`, `#REF!`, `#VALUE!` or `#NAME?` by cell, lists crowded slides, wide tables, leftover placeholders and blank pages, and gives you pictures of the first, middle and last pages to look at. Fix every issue it lists, then check again until the verdict is `pass`. Change the note afterwards and the check no longer counts: run it again.

A task that wrote an office note is refused when it is handed over for review until the note has a passing check. If the pages could not be drawn the verdict is `unavailable`: say that you checked the formulas and wording only, and do not describe how it looks. `office_export` says `checked: false` when you skipped it.

## Export, read the warnings, fix once

The export result has a `fidelity` line saying what was kept. If it also has `warnings`, they are faults a person would see at once (a crowded slide, a table too wide to read, a chart that fell back to a table, a formula that shows an error, a placeholder left in). Fix the note for each one, with `vault_patch_section` or a new version, and export again once. Then pass the `fidelity` line on to the owner in your reply, in your own words, together with the name of the file. Do not paste a link: the chat shows the file as a card by itself.

A plain note the owner already has, one `office_create` did not make, goes out with `vault_export` (`format` pdf or docx). Use `office_export` for anything `office_create` made.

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
- Do not make a second file when the owner asks you to change the first: edit the note with `vault_patch_section` or write a new version of it, then export again.
- Do not promise a pixel-exact layout, and do not claim the file looks good: you have not seen it. The files carry content, formulas, number formats, drawn charts and the house theme. Say what you made and the one thing to check.
