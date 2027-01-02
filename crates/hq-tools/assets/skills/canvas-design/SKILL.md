---
name: canvas-design
description: Show a plan, flow, mind map or screen as a picture, unasked when it beats words; also designs, charts and posters
hints: [design a screen, mockup, wireframe, app screen, ui design, ux design, landing page design, mind map, mindmap, flowchart, user flow, diagram, chart, graph, roadmap, timeline, sequence diagram, comparison table, poster, social graphic, brainstorm board, sticky notes]
provenance:
  mintedBy: hq
---

# Canvas design

HQ has its own canvas. You write what is on it as markup, and HQ places, draws and checks it. Nobody draws by hand and no other design app is needed. The canvas lives in a vault note; pictures are made from it.

These tools may not be in your tool list yet: they load on demand. Call `tool_search` with the word `canvas` first.

## Unasked, in a reply

The owner should not have to say "canvas". Draw when they would otherwise have to hold a shape in their head:

- a plan or process that branches, loops or has steps running side by side: `<flow>`
- how parts, devices or people connect, or who calls whom: `<flow>` or `<sequence>`
- a brainstorm, or one topic with many parts: `<mindmap>`
- something to be built on a screen: a phone `<board>`, before writing the code or the brief
- two ways a screen could look: two boards side by side

Do not draw a list, a single answer, a straight line of three steps, or what a short table already says. One picture per reply, and the reply still says the point in a line or two, so it reads without the picture.

For such a picture, `draw` it and answer: it shows in the reply. No `help` for a plain `<flow>` or `<mindmap>`, no `canvas_look` unless findings are listed, no `export`. When the work has a note (a plan, a study), give its `path` so the drawing lives with the words.

## Options with quantities and costs

To compare layouts of something to be built (a pen, a room, a shed) by materials and money, use `layout_study`, not a hand-drawn board: it computes from the dimensions and keeps unknown prices unknown. Call it with `action: help` first.

## Before drawing

Say to yourself in one line who will look at this and what it must get them to do or understand. A screen that does not answer that is decoration. If the owner's ask does not say, make the most likely reading and name it in your answer.

## Pick the kind

- Numbers to compare: `<chart>` (bar), over time: `type="line"`, shares of a whole: `type="donut"`.
- Options against criteria, or a price list: `<table>`.
- A plan or what happened when: `<timeline>`.
- Who calls whom, in order (devices, services, people): `<sequence>`.
- Choices and branches: `<flow>`. Ideas around one topic: `<mindmap>`.

A sheet or a document is still the place for numbers the owner will keep and add to. The canvas is for the picture.

## The steps

1. `canvas` with `action: help`. Read the markup once; do not guess element names.
2. `canvas` with `action: draw`, a `title` and the `markup`. Use real words and numbers in the owner's currency and places, never lorem ipsum. One board per screen or page. If the screens are for a product with a brand kit (`help` lists `brands`), put `brand="name"` on `<canvas>` and leave colours and radius to it.
3. `canvas_look` on the note. Look at the pictures, not only the findings: crowding, weak hierarchy, a button that does not stand out, a mind map with one huge branch.
4. `canvas` with `action: edit` to fix by element id (`read` shows an element's markup). Do not redraw a board to change one thing. To try another take on a screen, `copy` it and change the copy, so both can be compared. Look again.
5. `draw` and `edit` already show the picture in the chat. `canvas` with `action: export` only when the owner wants a file to share (`png`, `jpg` for small size, `svg` for design tools).

Two rounds of look and fix are usually enough. Stop when the findings are empty and the pictures read well.

## Several designers on one canvas

Worth it from about four boards that each need real thought. For less, draw it yourself.

1. `canvas` with `action: draw` and `show: false`: set `theme` and `accent` (or `brand`) on `<canvas>`, and give one empty, named `<board>` per screen.
2. `office_part` with `action: plan`, the note and a short `style` (who it is for, tone, what every screen shares).
3. Start one helper per board, with the returned `helper_brief` at the start of its prompt. Say in the prompt what its screen must do.
4. `office_part` with `action: status` to see who holds what. When all are done, `canvas_look` and fix what does not match between boards.

An agent with its own connection to HQ can work on the same canvas without `office_part`: `canvas` `edit` changes elements by id on the latest version, so two agents do not undo each other. Drawing over a whole canvas needs the `hash` from your last look.

## What makes it look right

- One clear thing per screen: a title, the key figure or list, one primary button.
- Space before boxes. Group with `gap` and `pad`; add a `<card>` only when a group needs a frame.
- Keep to the colour names so light and dark both work. Set one `accent` for the whole canvas.
- Phone first unless asked otherwise. Many of the people HQ builds for read on small, cheap phones: large text, big targets, plain words. For a mind map or flowchart, write `<mindmap>` or `<flow>` on its own with short labels, and do not put it on a desktop board.
- For a flow of screens, make several boards side by side and name them in order.

## Answering

Say in two or three lines what you made, what to check, and where it is. Do not paste the markup into chat.
