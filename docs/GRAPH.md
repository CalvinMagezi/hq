---
audience: owner
order: 88
summary: "Your notes and tasks as one picture: what is linked to what, how to open things from it, and what it costs to draw."
updated: 2027-01-01
---

# The Graph

The owner's notes and tasks as one picture: what is linked to what, and how it is growing. It is on
the web and the Mac app (`/graph`, from Notes or Tasks) and on the phone (the Graph row under search in Vault,
or the link under the lists in Tasks).

## What is drawn

| Point | From |
|-------|------|
| A note | every listed row of the note index |
| A task | every live task; done and shelved ones only with the Done switch; archived ones never |
| A task list | each list with a drawn task, which its tasks hang from |

| Line | From |
|------|------|
| Note to note | the link index (`note_links`, aliases included) |
| Task to note | `task_links` of kind `vault_note` |
| Task to task | sub-tasks, dependencies and `task_links` of kind `task` |
| Task to its list | the task's list, drawn fainter |

Topics, people and the entity graph are not drawn. The entity graph is mostly capitalised words, so
it would add noise, not knowledge.

## Cost

The server (`hq_db::vault_graph`, `GET /api/graph`) reads the database only: no note is opened and
no model is called. The layout and drawing happen on the device that shows it
(`apps/hq-web/src/lib/graphLayout.ts`, `graphDraw.ts`), with no graph library:

- folders and lists are packed as discs, which is a readable picture before any simulation;
- a bounded settle of 90 passes then runs in slices of about 12 ms, and stops;
- a frame is drawn only when something changed, so an open graph that is not touched does nothing;
- a big picture, or one slow to draw, is drawn once and slid and stretched while a finger is on it,
  then drawn sharp again.

## Opening things

A tap chooses a point and lists what is joined to it. A second tap, or Open, opens the note or
task. On the phone the page hands an `hq://notes/…` or `hq://tasks/…` link back to the app, which
opens its own screen. For ten minutes the graph comes back to the same spot.
