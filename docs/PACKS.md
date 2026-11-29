---
audience: build
order: 60
summary: "The deployment pack format: a data-only folder that changes HQ's colors, wording and narrow defaults."
updated: 2026-11-29
---

# Deployment packs

> **Status: nothing loads a pack yet.** This page describes the manifest and the checker in the
> `hq-pack` crate. HQ does not read `pack:` from its config, the web and Android apps do not ask for
> a pack, and no `hq pack` command exists. Those parts come in later changes (see
> `docs/plans/deployment-packs.md`). Until then a pack is checked by tests only.

A pack is a small data-only package that changes how HQ looks and reads for one group of people:
brand colors (light or dark), the app name, replacement wording, which tools and built-in skills
stay on, a few defaults, and the order of the first-run steps. It can narrow what HQ offers. It can
never add or switch on anything.

With no pack, HQ is exactly what it is today.

## What a pack is

A directory that holds one file named `pack.yaml` and nothing else. No scripts, images, skill
bodies, hidden files (so no `.DS_Store`) or sub-directories. The checker refuses:

- any other entry, of any kind, in the directory;
- a symbolic link, as the directory or as the manifest (unix: the directory is opened once without
  following links and the manifest is opened relative to it), and a pack path that ends in `/`, `.` or `..`;
- (unix) a directory or manifest that the group or everyone can write, or that belongs to a user
  other than the one running HQ (root is accepted), and a manifest with more than one hard link;
- a manifest over 256 KiB, or that is not UTF-8;
- YAML tags and tag directives (`%TAG`), found by the YAML parser itself, so quoting does not matter;
- unknown keys at any depth, files nested deeper than 64 levels, and files that expand aliases past a limit.

A pack is untrusted input: it can come from outside this machine. The checker never panics on any
input.

## Manifest, schema 1

```yaml
schema: 1
name: example-field          # a-z, 0-9 and -, 1 to 40 characters
version: 1.0.0               # letters, digits, . + and -, up to 20 characters (quote a bare 1)
brand:
  app_name: Example Field    # 1 to 40 characters, same text rules as strings
  mode: light                # dark (default) or light
  tokens:                    # every token is optional; unset ones take the mode's stock value
    surface_000: "#F9F9F9"
    ink: "#000000"
    accent: "#006B1A"
strings:                     # keys must exist in apps/strings/en.yaml
  document_title: "{place} · Example Field"
  state_connected: "Connected to Example Field"
tools:
  categories: [tasks, vault, search]   # keep only these tool categories (omit to keep all)
skills:
  builtin: [hq-tasks]                  # keep only these built-in skills (omit to keep all)
defaults:                              # only the keys listed below
  default_model: relay
  mobile.data_saver: true
first_run: [chat, notifications]       # order and subset of: phone, chat, notifications
```

Every section is optional except `schema`, `name` and `version`. The checker reports every problem it
finds in one pass.

### Colors

Each color is exactly `#RRGGBB`. Names, short forms, `url(...)`, `var(...)` and anything after the
six digits are refused. These pairs must also be readable, after unset tokens take their stock value:

| Pair | Minimum contrast |
|------|------------------|
| `ink` on `surface_000`, and on `surface_100` | 4.5 : 1 |
| `on_accent` on `accent` | 4.5 : 1 |
| `ink` on `surface_200`; `ink_muted` on `surface_000` and on `surface_100` | 4.5 : 1 |
| `on_danger` on `danger` | 4.5 : 1 |
| `line`, `link`, `danger` and `warn`, each on `surface_000` | 3 : 1 |

| Token | Used for | Stock dark | Stock light |
|-------|----------|-----------|-------------|
| `surface_000` | app ground, top bar, lists | `#000000` | `#F9F9F9` |
| `surface_100` | bars, cards, sheets | `#231F20` | `#FFFFFF` |
| `surface_200` | selected row, dialog, user bubble | `#322E2F` | `#F1F2F2` |
| `ink` | text | `#FFFFFF` | `#000000` |
| `ink_muted` | secondary text | `#D0D2D3` | `#555555` |
| `line` | control borders | `#8A8687` | `#767676` |
| `hairline` | dividers, card outlines | `#4A4647` | `#D0D2D3` |
| `accent` | primary action color (web `--brand-green`, `--action-border`, `--text-green`) | `#22FF37` | `#006B1A` |
| `on_accent` | text on `accent` | `#000000` | `#FFFFFF` |
| `link` | links, focus ring | `#00ADEE` | `#00668F` |
| `danger`, `danger_hover` | destructive actions | `#FF6B6B`, `#FF8F8F` | `#C4001A`, `#A30016` |
| `on_danger` | text on `danger` | `#000000` | `#FFFFFF` |
| `warn` | needs-attention marks | `#FFB300` | `#8A5A00` |
| `mark_ground` | behind the HQ mark only | `#0A0A0F` | `#0A0A0F` |

The stock dark values are today's web and Android theme. Stock light starts from the web's existing
light block, which also fixes `--action-border` at `#000000`; the `accent` row above would change
that border, so a later change that maps tokens to the web must keep `--action-border` fixed or say
so. Where that block sets nothing (`accent`, `on_accent`, `on_danger`, `mark_ground`) the
light value above was chosen so the stock palette passes the checks a pack faces.

### Words

A key under `strings` must be a key in `apps/strings/en.yaml`. A sentence is replaced by a sentence,
a plural by a map of plural forms that includes `other`. A replacement must:

- keep the same `{placeholders}` as the sentence it replaces (a plural's `one` form may leave the
  count out, its `other` form may not);
- pass the text rules below, and be at most 500 characters.

Many sentences say "HQ". The app name changes only where a pack overrides those sentences; there is
no find-and-replace across the catalogue. Renaming a catalogue key later makes a pack that overrides
it fail validation, and the message names the key.

### Text rules

The app name (40 characters at most) and every replacement sentence share one check. Refused:

- control characters, and the invisible or direction-changing ones: soft hyphen, Arabic letter mark,
  U+180E, zero-width and direction marks (U+200B to U+200F), line and paragraph separators and
  embeddings or overrides (U+2028 to U+202E), word joiner and isolates (U+2060 to U+206F), the byte
  order mark (U+FEFF), and the other Unicode format characters (category Cf);
- text that is empty once whitespace and those characters are ignored;
- `//` anywhere, after turning the fullwidth colon and slash into `:` and `/`, which covers
  `https://` and look-alikes. Bare domain text such as `example.com/login` is not detected;
- `%`.

### Tools and skills

`tools.categories` and `skills.builtin` list what to keep. The result is the intersection with what
HQ already offers. Names are plain (`a-z`, `0-9`, `-`, `_`), non-empty and without repeats. This
crate checks syntax only; whether a category or skill exists is for the loader.

### Defaults

Only these keys, with a plain `true`/`false`, number or short text (200 characters at most):

| Key | Meaning |
|-----|---------|
| `default_model` | the model new chats start on |
| `chat_turn_timeout_secs` | seconds a chat turn may run |
| `mobile.data_saver` | the phone's data saver |
| `governance.background_review` | background review of notes |

A deny list is checked first, as a second fence, and wins over the allowlist. A pack can never set:

- any key containing `api_key`, `token`, `secret`, `password` or `key_file`;
- `profile`, `lite`, `vault_path`, `pack`;
- anything under `governance` except `background_review` (so no bash, sandbox, network or ask-owner setting);
- any `web_*` key;
- `providers`, `backends`, `remote_mcp`, `github_write`, `skills`, `self_update`, `backup`, `relay`,
  `mcp_connector`, `bridge`, `agent_host`, `companies`, `http_referer`, `searxng_url`,
  `web_search_peer`, `task_peer`, `url`, `local_only`.

### First run

`first_run` lists the Get started steps to show, in order: `phone`, `chat`, `notifications`.
Unknown or repeated ids are refused, and so is an empty list (as with `tools` and `skills`).
Leave `first_run` out to keep the stock list.

## What the apps would see

The checker builds a `PackView`: name, version, app name, mode, every token resolved to `#RRGGBB`,
the string overrides with their placeholder order, and the first-run order. It leaves out tools,
skills and defaults on purpose, because the apps do not need them and they say which kind of
deployment this is.

## How to turn it on

Not yet possible. The planned switch is one owner-only config key, `pack: /absolute/path/to/dir`
(or `HQ_PACK`), read once at start, with the pack kept outside the vault. A pack that fails the
checks will stop HQ with the checker's messages rather than half-apply. See
`docs/plans/deployment-packs.md`.
