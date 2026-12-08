---
audience: build
order: 31
summary: "Desktop mods: one small JSON file that changes the Mac window's colors, adds buttons that type a command, or adds panels HQ fills in."
updated: 2026-12-08
---

# Desktop mods

> **Status.** The desktop app reads `~/.hq/desktop/mods/`, asks before a mod turns on, paints its
> theme and offers its actions ([DESKTOP.md](DESKTOP.md), "Mods"). The Mac's host can put, switch,
> undo and remove a mod (`desktop.mod_*`, [AGENT_HOST.md](AGENT_HOST.md)), and the chat tool
> `desktop_mod` calls them after you approve a card. Not built yet: panels, which the checker accepts
> and the window does not draw, and a queue for when the Mac is off (HQ says so and you ask again).

A desktop mod changes HQ's desktop window: its colors and terminal font size, buttons and keys that
type one command into one of your own terminals, and panels whose content HQ fills in. It is one
JSON file and nothing else: no script, markup, style sheet or address. That is the whole point.
Everything a mod can do is listed in plain sentences by `hq_mods::summary`, and those sentences
(with the whole file) are what you say yes to, on your phone or on the Mac.

## The file, schema 1

```json
{
  "schema": 1,
  "id": "evening",
  "name": "Evening",
  "about": "Warmer, larger terminals for late work",
  "theme": {
    "background": "#1b1612",
    "foreground": "#eadfcf",
    "accent": "#d79a55",
    "sidebar": "#141110",
    "font_size": 15
  },
  "actions": [
    {
      "id": "tests",
      "label": "Run hq tests",
      "key": "cmd+shift+u",
      "folder": "~/code/hq",
      "run": "cargo nextest run -p hq-tools",
      "in": "new_tab"
    }
  ],
  "panels": [{ "id": "today", "title": "Today", "place": "sidebar" }]
}
```

| Key | What it is | Checked |
|---|---|---|
| `schema` | Always 1 | Any other number is refused |
| `id` | The file's name, `a-z`, `0-9`, `-` | Up to 40, not starting with `-` |
| `name`, `about` | What you see | Up to 40 and 160 characters, no control or invisible characters |
| `theme` | `background`, `foreground`, `accent`, and optionally `sidebar`, `cursor`, `selection`, `ansi` (16 colors) and `font_size` | `#RRGGBB` only; text on its background at least 4.5:1 and accent or cursor at least 3:1 (the WCAG check deployment packs use); font size 10 to 24 |
| `actions` | Up to 12 buttons, each with an optional key | See below |
| `panels` | Up to 4 titled boxes in the sidebar or the status line | Content comes from HQ later; the file holds none |

Unknown keys are refused at every level, so a mod cannot carry anything the checker does not know.
A file over 32 KB or not UTF-8 is refused before it is parsed.

### Actions

An action types its `run` line, followed by Return, into one of your own terminals: a new tab in the
space for `folder` (`new_tab`, the default), a new space (`new_space`), or the terminal you are
looking at (`this_pane`). It runs only when you press its button or key, never by itself.

- `run` is up to 500 characters with no control or invisible character. A newline, an escape
  sequence, a zero-width space or a direction mark (which can make a command read differently from
  what it does) are all refused.
- `folder` is `~` or a folder under it, with no `..`.
- `key` is Cmd with Shift, Option or both, and one letter or digit (`cmd+shift+u`). Ctrl, Cmd alone,
  and any key in `hq_mods::RESERVED` (the window's own and the usual macOS ones) are refused, and two
  actions may not share a key.

A changed mod asks for your yes again only when an action is new or different
(`hq_mods::needs_new_consent`). New colors, names or panels do not ask, since none of them can run
anything.

## Approval and the digest

`hq_mods::digest` is the SHA-256 of the file's bytes. A yes names the digest it was given for, so a
file changed afterwards is a different mod and is checked again.

The design study behind this, with what Claude's own mods and other editors do and why HQ's are data
only, is in the project's research notes (desktop mods, 2026-12-08).
