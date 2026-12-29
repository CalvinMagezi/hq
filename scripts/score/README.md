# Task score

Does HQ finish the kinds of thing an owner asks for, does it reach for its own abilities without
being told, what does that cost, and how often does it need the owner? `tasks.json` holds 15
invented tasks. The asks never name a tool.

## Three ways to look

**1. Free check (no model, about two minutes).** Run it before and after any change to prompts,
tool descriptions or routing.

```bash
cargo build -p hq-cli -p hq-host
python3 scripts/score/score.py --hq target/debug/hq --scripted
```

For each ask it shows the size of the first request, whether the expected tool is sent up front,
and whether HQ's per-turn hint names it. It says nothing about what a model would then do.

**2. Full score (a real model, spends your key or plan).**

```bash
python3 scripts/score/score.py --hq target/debug/hq \
    --kind openrouter --model <model> --key-env OPENROUTER_API_KEY
```

Each task gets one message, plus one "Go ahead and finish it." if the checks do not pass. Approval
cards are allowed automatically and counted. "Needed the owner" is cards plus questions plus
nudges. `--only a,b` runs some tasks, `--no-web` leaves out the one that searches the internet.

**3. Real use (no model, reads history).** What HQ did with the owner's actual messages:

```bash
python3 scripts/score/measure.py --db copy-of-vault.db --since 2026-01-01
python3 scripts/score/measure.py --chat-cache ~/Library/WebKit/<desktop app id>
```

It prints counts only.

## What a task looks like

```json
{ "id": "…", "kind": "…", "ask": "what the owner would type",
  "vault": { "path/in/vault.md": "seeded text" },
  "project": { "name/file.py": "seeded code, reached through {project} in the ask" },
  "expect": ["canvas"],
  "finished": [{ "check": "mentions", "all": ["regex"] }] }
```

`expect` lists abilities from `ABILITIES` in `measure.py`; reaching any one counts. Checks are
`reply`, `mentions` (reply or a new file), `file`, `changed`, `command` and `reminder`, and all
must pass.

A new file counts wherever HQ saves it inside its throwaway home, outside hidden folders. Seeded
notes are indexed before each task, so search finds them as it would in a real HQ. Notes HQ writes
during a task are not indexed again.

Tasks worded from real work stay out of this repository. Keep them in your own file and pass it
with `--tasks`.

## Limits

- A real run is not fenced in. HQ's approval cards are allowed automatically and its commands run
  with your rights on the machine; the throwaway home does not stop them reaching the rest of it.
  Use a spare machine, or run the whole thing inside a sandbox.
- One computer only, and no coding agent is installed in the throwaway HOME, so it cannot show work
  spread across machines, and a helper that is started does no work.
- No screen or phone is attached, so a device task has no finish checks. It only shows whether HQ
  reaches for one.
- A check looks for names and numbers. It does not judge whether a page or a document reads well.
- One run of a real model is one sample. Compare several before trusting a small difference.

The tests of the scorer itself: `python3 scripts/score/test_score.py`.
