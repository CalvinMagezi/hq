# Full pass: an agent you name gets your computers for a few hours

The owner wants to work from a phone and a tablet, with a trusted agent doing the typing on their
machines. A card for every step defeats that. A full pass is one card: this agent, these
computers, this many hours.

It is the widest thing HQ hands to anyone outside, so this page says plainly what it covers, what
it does not, and what it cannot promise.

## Who can hold one

One claude.ai or ChatGPT connection with full or agent access, or one agent with its own key, as
the gateway proves it. Not a helper, not HQ's own keys, not a read-only, notes or tasks
connection. A connection is shared by every chat that uses it, so the pass is too. An agent holds
one pass at a time.

Pausing the agent's key or disconnecting the connection ends its pass.

## How it is given

- The agent calls `full_pass` with `request`: computers, hours (4 if left out, at most 24) and its
  reason.
- Or the owner asks HQ's chat, which calls `give`.

Either way one card names the agent, the computers, the hours and what still asks. It is not
answered from a locked phone. The pass starts when the agent next calls HQ, within two hours of
the request.

HQ's own phone or computer can never be named. A computer added later is not included. A computer
whose HQ is too old to hold a command to a time limit is refused, and so is every computer while
`agent_host.sandbox.mode` is `none`, because HQ's own files could not then be hidden.

## What runs with no card

- Commands and terminals (`run`, then `send` one line at a time), with the owner's logins and the
  open sandbox. HQ's own files stay hidden from them.
- Moving and changing files, and starting a coding tool, from those commands.
- The screen of those computers and of phones plugged into them (`computer_screen`). A step marked
  as paying, sending or deleting still asks, as before.

## What still asks

One yes for exactly that command or line, once:

- paying;
- writing to other people;
- deleting a calendar event;
- merging a pull request, or pushing to a `main` or `master` branch;
- deleting outside a project;
- sending a key or a login off the computer;
- changing what HQ may do, its files, or what starts by itself;
- tapping a phone by command, which could press Approve on a phone beside it.

A command that would wipe a disk or a home folder is refused and never asked. The agent cannot
widen or extend its own pass: more is a new card.

## Ending it

- `end`, by the agent. HQ's chat can end any pass.
- The hours run out.
- Stop everything, which also forgets requests and unused yeses.
- Locking a computer (`hq host lockdown`), for that computer.

## When a computer is cut off

Everything a pass starts carries a time limit on the computer itself: 30 minutes, or what is left
of the pass if that is less. While the pass runs, the daemon renews it every minute. If HQ cannot
reach the computer, or HQ stops, the computer ends the command by itself within 30 minutes. A
command ended by hand or by Stop everything while the computer does not answer is also closed as
soon as it does.

## What it cannot promise

- HQ judges a command from its words. A script written to a file first hides what it does.
- A terminal opened by the pass can start a program that detaches from it. Neither the time limit
  nor Stop everything finds that program.
- The screen relies on the agent marking a step that pays, sends or deletes.
- A hostile web page or message the agent reads could steer it. The pass trusts the agent you
  named as far as you trust what it reads.
- On a computer where the sandbox program is missing, commands do not start.

## Tests

`crates/hq-tools/src/full_pass/tests.rs` and `full_pass/rules.rs`, and the host's time limit in
`crates/hq-host/tests/host.rs`. They use a scripted computer. Nothing here has run a pass on a
real machine.
