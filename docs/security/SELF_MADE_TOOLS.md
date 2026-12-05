# Self-made tools

HQ can make a small tool for a job that keeps coming back and that no tool, skill or installed
program covers (reshape an export, total a statement the same way every time). The owner reads the
code once, on a card. After that HQ runs the tool from the owner's chat with no card, inside a
sandbox, on a computer.

Code: `crates/hq-tools/src/my_tool.rs` and `my_tool/`, the run `crates/hq-host/src/tool_run.rs`.

## What a tool is

A few small files and an interpreter (`python3`, `node`, `bun` or `sh`). At most 4 flat files, 300
lines and 12 KB in all, 300 characters a line, no hidden or direction-changing characters
(`hq_core::tool_bundle::check`). It reads text on stdin and prints text. Anything bigger is a job for
a coding helper, not a tool: the limit is what a person can read on a phone.

## What makes it safe

Review reads intent. The sandbox bounds effect. The digest ties the two together.

1. **The card shows everything.** `register` waits for the owner on a card with the whole source,
   the computer, the folders it may read and write, and the test input (`my_tool::card_text`). That
   text is read from the stored draft and folded into the approval (`approval_note::bound_digest`),
   so a draft changed after the owner read it needs a new approval. Other cards are capped at 3,000
   characters; this one at 16,000, because a card that cut the code would not be a review.
2. **The approval names the exact bytes.** The digest covers interpreter, entry file and every file
   (`tool_bundle::digest`). HQ recomputes it before every run, and the computer's host recomputes it
   again and runs a read-only copy named by it.
3. **No model text becomes a command.** The owner's approval lives in `config.yaml` `self_tools:`
   (name, computer, interpreter, entry, digest, folders). The command is `[interpreter, entry]`,
   built by code from that entry. The config file is hidden from helpers and refused by file edits.
4. **The sandbox.** No network, other processes hidden, the tool's own folder read-only, one scratch
   folder writable, an empty environment. Under the home folder only the interpreter, the scratch
   folder and the folders the owner granted can be read. The host refuses grants of the home folder
   itself, dot folders, `Library`, login folders and system folders. With no sandbox program the run
   is refused, never run bare. Time (30 s, 120 s at most), output (64 KiB) and scratch size (50 MB)
   are bounded; memory and CPU are not (`docs/techdebt/tool-run-no-resource-limits.md`).
5. **Outside text.** A chat that read outside text (a web page, an email) cannot `propose` a tool
   with folder access, and a `register` card then opens with a warning. A run of a tool with folder
   access asks again in such a chat. A tool with no folders can only turn its input into output, so
   its runs add no taint.
6. **Only the owner's typed turn has the tool.** `enable`, `remove` and `register` run only with the
   owner's approval attestation (`owner_attestation`); `disable` needs none because it only narrows.

## Staying small

A tool that nobody runs for 14 days turns itself off (daily daemon task `self-tools-idle`). It says
nothing then; the weekly adoption digest lists the names. Bringing one back is `enable`, on a card.
At most 20 tools are on. Replacing a tool is a new `register` of the same name; the old source is
deleted. The sweep never edits the config file and never deletes code.

## What stays on the device

Which tool was used, how often and when is adoption data (`ADOPTION_DATA.md`). It lives in
`self_tool_state`, orders nothing a model sees and is never in `list`, `show` or `run` output. A
model-facing refusal for an off tool says "off", not why. The scorecard counts tools made, on,
switched off unused, runs and failed runs, never a name. The per-turn hint
(`my_tool::hint_line`) ranks only on the message and on each tool's name, purpose and hint words,
and names only tools that are on.

## What is not covered yet

- Seatbelt (macOS `sandbox-exec`) is built from the same policy but the real check is a run on the
  owner's Mac; the Linux bubblewrap path has real tests.
- No memory or CPU limit (see the tech-debt note).
- A rejected proposal is not counted anywhere.
