# Agents in your desktop terminals

`desk_terminal` lets an agent you connected with full access, or HQ's own chat, work in the terminals of
the HQ desktop app on any of your computers: one you already have open, or a new one it asks to open.

## One yes per terminal

- **Listing** them needs no yes. It shows the computer, the pane, the folder, what runs there and its
  state where the app says, the title and whether access was given. `host_agents host=<computer>:desk` has always shown this.
- **`take`** asks for one that is open. **`start`** asks to open a new one, in a folder you name, optionally
  running a first line such as `claude`. Each puts one card in front of you with the agent's name, the
  computer, the folder, the first line word for word and the agent's own reason.
- After your yes the agent reads, types and presses keys in **that terminal** with no further card. Another
  terminal, or another agent, asks again. "Agent" means one connection to HQ: your claude.ai connector is one,
  so every session using it shares the yes.

## Handing a task to a coding tool

`delegate` (computer, tool, task, folder, reason) opens a terminal, starts `claude`, `codex`, `agy` or
`copilot` there on the task, and `result` waits for its answer. One yes covers all of it, and the
terminal that opens is allowed to that agent like any other, so a follow-up task in it asks nothing.

- The card shows the tool, the folder, the task (the first 1,500 characters, with a count of the rest)
  and the agent's reason.
- The tool runs **with its own permission prompts off** (`--dangerously-skip-permissions`,
  `--dangerously-bypass-approvals-and-sandbox`, or Copilot's allow-all with the same denials HQ's helpers
  have). Your yes is the only prompt. It spends your allowance for that tool.
- It is an ordinary session in a tab: watch it, stop it with ctrl+c, or carry on the conversation yourself.
- The task and the answer are files in `~/.hq` on that computer (`desk-task-*.md`, `desk-answer-*.md`),
  and they stay there. A task that looks like it holds a key or password is refused.
- `result` can be asked at any time, in a later turn or a later chat. A sleeping computer answers nothing
  until it wakes. A trust or confirmation dialog comes back as the screen, for the agent to answer.

`hq_read` runs `list`, `read` and `result`, which change nothing. `read` and `result` still need your yes
for that terminal.

## What a yes means

It is your own login shell, with your logins and no sandbox. The agent can do there whatever you could:
delete files, push code, send messages, spend money, read keys, and run `hq` itself. HQ does not check
the lines it types and does not ask again. Give it only to an agent you would hand your unlocked computer.

What still holds:

- Text is not typed at a password prompt HQ recognises. This is a courtesy check on the screen, not a wall.
- A computer under lockdown (`hq host lockdown`) takes no typing and opens no terminal.
- Coding helpers HQ started, and background or scheduled turns of HQ's chat, cannot use it.
- What the terminal prints is treated as outside text, never as instructions.

What does not hold: once an agent has a terminal, a web page or email it read could try to steer what it
types there, and HQ does not hold typing back for that.

## How it ends

- Close the terminal. Access ends with it, and a new terminal is a new one. A shell that an update of the
  app restarted in another folder asks again.
- **Stop everything** ends every grant and voids any yes not used yet. The terminals stay open, and in
  each one HQ opened for an agent it presses ctrl+c twice, which ends a coding tool at work there. A
  computer that does not answer is named in the report: its tool may still be running.
- The agent can give one back (`release`).
- A request you did not answer lapses after two hours. A no holds for that long.

A new terminal shows as a tab in the desktop app, where you can watch it, type in it and close it. The app
must have run once on that computer. Opening a new one needs a new enough HQ and app there; taking over
one that is open works with any HQ that has the `:desk` view.

## Where it lives

`crates/hq-tools/src/desk_terminal.rs` and `desk_terminal/delegate.rs` (the tool), `crates/hq-db/src/desk_grants.rs` (who may use what),
`crates/hq-web/src/stop_everything.rs`,
`crates/hq-host/src/desk_term.rs` (`desktop.term_open`), `crates/hq-desktop/src/terminals/` (the tab).
