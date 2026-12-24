# Changing a file in place

An Excel, Word or PowerPoint file that came from somewhere else can be changed without becoming a note. `office_open` with `look: true` shows what it holds; with `set` it writes a changed copy to `Exports/`. The original is never written. Only the parts a change touches are rewritten (`crates/suite/hq-suite-patch`), so styles, merges, dropdowns, charts, pictures and slide designs stay. All the changes in one call are made, or none.

Use the note route (`office_open` without `look` or `set`) when the job is restructuring. A file exported from a note has HQ's own look.

## Workbooks (`.xlsx`)

`look` lists tabs and cells. `set` takes `{sheet?, cell, value, expected?}`, at most 500.

Saved results matter because a phone preview, and LibreOffice as it comes, show them without working anything out. After a change, every formula that reads a changed cell gets HQ's own result where the engine agreed with the file before the change, and no saved result otherwise (`recalc.rs`). Those cells are named in `warnings`, and the program that opens the file fills them in.

Refused: a cell inside an array formula, the first cell of a formula other cells copy, a cell covered by a merge, a table's column name, and any workbook the capped reader refuses (macros, links to other files, embedded objects, over 20,000 rows or 100 columns).

## Documents (`.docx`) and decks (`.pptx`)

`look` numbers the paragraphs through the whole file: a document's body, headers and footers, or a deck's slides in the order they show, each with its speaker notes. `set` takes, at most 200:

- `{paragraph, text, expected?}`: the paragraph's new text. It is compared word by word with the old, and only what differs is rewritten, so a bold name or a coloured figure keeps its look.
- `{find, replace, paragraph?, all?}`: words swapped where they are. More than one match needs `paragraph` or `all`.
- `{after, text}`: a new paragraph (one per line) with the settings and letters of that one, such as another bullet.
- `{paragraph, delete: true}`.

Refused: page numbers, dates, contents lists and other text the program fills in; text in a Word text box; removing a paragraph that holds a picture or a page layout, or the only one in a table cell; a line break inside a slide paragraph.

## Not supported

Adding or removing rows, columns, tabs, table rows or slides, and changing how anything looks. Longer text is not reflowed for you: a slide box can overflow, so look at the pages before sending.
