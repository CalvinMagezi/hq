# Design canvas

HQ can write documents and sheets. It could not show a screen, a map of ideas or a flow without
sending the owner to another app. The canvas is its own drawing surface for that work: app and web
screens, mockups, mind maps, flowcharts, posters and brainstorm boards, from the phone.

## The choice that shapes it

The agent writes structure and words. It never writes coordinates. Research on agents drawing
designs (and our own renders) agree: a model that places pixels overlaps text and drifts, while a
model that declares layout and lets a compiler place it makes far fewer mistakes, and fewer still
when the result is checked and looked at before it is done. So:

1. Markup in, pictures out. `<board>`, `<row>`, `<col>`, parts of a screen, `<mindmap>`, `<flow>`.
2. The engine does all geometry: flexbox and grid (taffy), text measured with the bundled Inter
   font (rustybuzz), and its own mind map and flowchart layouts.
3. The engine says what a person would see wrong, by element id: cut-off words, low contrast,
   things off the board, targets too small to tap, links to nowhere.
4. The agent looks at the picture and fixes by id (`edit`), without redrawing the whole board.

Pictures are judged on a phone. A diagram takes a shape that reads there (a wide mind map becomes
cards, a wide flow runs downward), a board of only diagrams takes their size, and the checks say when
words come out too small or content sits in one corner of a fixed board.

It is pure Rust and draws with resvg, which HQ already ships for document export, so it adds a
few crates and about 800 KB of fonts. No browser, no GPU, no service. On a desktop-class x86 core
a layout takes a few milliseconds and a phone board draws in well under 100 ms.

## Where things live

- `crates/hq-canvas`: the engine. No HQ dependencies. The markup is in `assets/REFERENCE.md`, and
  a test draws every example in it.
- `crates/hq-tools-canvas`: the `canvas` and `canvas_look` tools.
- A canvas is a vault note with `suite_kind: canvas` and one fenced `canvas` block, so it is
  searchable, versioned by Undo and editable as text like any note.
- Exports go to `Exports/<month>/`, the pictures looked at to `Exports/Checks/<name>/`.
- The web app shows a canvas note's boards under "See the pages".
- `draw` and `edit` put a PNG of the canvas in the reply (`show`, on for up to four boards), so a
  diagram takes one call. A later picture of the same note replaces it. The web chat is told to
  draw unasked when a picture is easier to follow than words.

"Infinite canvas" means an unlimited plane of named boards: boards are laid side by side or
placed by hand, and the whole plane can be exported as one picture.

## Shared canvases

A board, mind map or flowchart is one part, so several writers can hold one each. Helpers go
through `office_part` (the same leases as documents): a helper sees its own board, the markup
rules and a picture, and a write is refused if the board changed since it read it. A shared id
on another board is renamed, not refused, because helpers cannot see each other's ids. Agents
with their own connection use `canvas edit`, which applies by id to the latest note; drawing
over a canvas needs `if_hash`. Over MCP, `canvas_look` and `office_part` hand back real images.

Not built: a lease visible to `canvas edit` (HQ can still change a board a helper holds, and the
helper's write is then refused), and parts smaller than a board.

## Stages

1. **Done in the first change:** engine, both tools, checks, PNG, JPG and SVG, web note pages, a
   `canvas-design` skill.
   Added since: bar, line and donut charts, tables, timelines and sequence diagrams.
2. **Brand kits.** Done for colours, logo and corner radius: `<canvas brand="name">` reads
   `Notebooks/Projects/<Name>/Branding/brand.yaml`, whose optional `canvas:` block sets `bg`,
   `surface`, `text`, `radius` and `theme`. The brand's font is not applied: the canvas draws
   with Inter only.
3. **Handoff to code.** Export a screen as HTML and CSS a coding helper can start from. PDF export.
4. **Reuse.** Named components used across boards, and a board dropped into a deck or document as
   a picture.
5. **In the apps.** Draw canvas blocks inline in chat and notes on web, desktop and Android.

## Layout studies

`layout_study` (engine `crates/hq-study`, tool in `crates/hq-tools-canvas`) is one canvas note read five
ways. The problem: choosing between building something as it is, patching it or enlarging it, with
numbers a person can check. The note holds a `study` block (the source) and a `canvas` block drawn from it.

| Action | What it does |
|---|---|
| `explain` | Traces a shown total to its lines, measurements and prices |
| `design` | Edits measurements, prices and alternatives, and imports Ekifo ingest lines |
| `simulate` | With `changes`, a what-if that saves nothing. Without, exports a comparison sheet note, a GLB per option and its binding file |
| `operate` | Words one review task for one revision of one option. The caller creates it after the owner says yes, then links its id |
| `inspect` | Shows evidence, age of each reading and quote, uncertainty and what is still unknown |

An unknown price or dimension is never counted as zero: the total says "known subtotal" and lists what is
missing. A revision is a hash of the numbers an alternative uses, so a changed dimension marks earlier
exports, decisions and tasks stale and keeps them. A binding file (`site.model_binding.v1`) ties GLB node
names to entity ids, and says `null` where there is none.

Try it: `cargo test -p hq-study && cargo test -p hq-tools-canvas study`. The made-up example is
`crates/hq-study/assets/example.json` and the format is `crates/hq-study/assets/REFERENCE.md`.

Known limits: no tapping a shape to select it (every element has a number and an id, asked for in chat);
the yes before a task is a conversation, not a card of its own (`task_create` keeps its own rules); a field
measurement is matched to a study measurement by its label; the 3D view is low detail (posts, rails,
boxes); planned areas from a capture app are not read as current; nothing is sent back to Ekifo.

Migration: none. No database or config change, and notes without a `study` block are untouched. Rollback:
revert the change; study notes stay readable Markdown and their drawings stay canvas notes.

## Deliberately not built

- No human drawing surface. The owner asks in words; the output is pictures.
- No free-form vector editing (bezier curves, masks). Real images come from image generation or
  the vault and are placed with `<image>`.
