---
audience: owner
order: 86
summary: "Take back what one reply changed with Undo, or take back every permission at once with Stop everything."
updated: 2026-12-23
---

# Undo and Stop everything

Two ways to take things back. **Undo** is small: it reverses what HQ changed while answering one
message. **Stop everything** is large: it takes back every permission HQ holds and stops every helper.

## Undo on a reply

When HQ changes your notes, moves messages between topics, or clears items from Needs you while it
answers you, the reply carries one line such as "HQ changed 3 notes" with one **Undo**. It is the same
on the phone and the web, and it stays on the reply, so you can use it later.

What Undo does:

- A note HQ changed goes back to the text you had.
- A note HQ made goes to the Trash, where Restore brings it back.
- Messages HQ folded, unfolded or settled go back where they were.
- Items HQ cleared from Needs you come back (clears older than 30 days stay cleared).

What it leaves alone: a note you edited or kept since, a note a later reply changed again, and a topic
move you built on afterwards. Afterwards the line says in words what was taken back and what was left.

Undo covers the vault and the chat. It does not unsend a message, unmerge a pull request or reverse a
command run on a computer: those are the things HQ asks you about before it does them
([What HQ asks you](WHAT_HQ_ASKS.md)).

## Stop everything

**Stop everything** is on the Helpers page on the web and the phone (`hq stop-everything` in a
terminal). One press, and HQ:

- stops what it is doing: every reply it is in the middle of, in any chat, and the work it started
  inside itself. What a reply had written so far stays (from a terminal, a reply in progress goes on;
  stop it in the app);
- takes back every command and folder you allowed on a computer, every command and folder allowed for
  helpers, every sandbox grant and every standing rule;
- declines every request still waiting for your yes or no;
- ends every approval to run a helper without its sandbox;
- ends every full pass an agent holds over your computers;
- ends every agent's access to your desktop app terminals, and presses ctrl+c twice in the ones HQ
  opened for an agent, so a task running there stops. The terminals stay open: they are yours;
- closes every terminal it keeps open on a computer, and what was running in it. A computer that is off
  or out of reach keeps its terminal, but HQ can no longer type into it without asking you;
- stops every running helper. Helpers keep their work and can be resumed;
- ends the commands HQ runs in the background on a computer, and programs a helper started that are
  still running after it.

There is no list of things to keep: anything HQ needs again asks you again. A step that fails (a
computer that does not answer) is named and the rest still run, and one Inbox line says what it did.
A helper or background command on a computer that did not answer is not forgotten: HQ stops it as
soon as that computer answers, and says so. Terminals there are not tried again.

No model can press it. The route sits behind your own sign-in, and a test fails if any tool HQ's model
can call ever names it. HQ can tell you where the button is.

Not covered on purpose: a computer's own lockdown (`host_lockdown`, which is undone only at that
machine), a reply being written in Telegram or Discord, what the claude.ai connector was granted, and the sites HQ may read without asking (those are
on the Access page).

The exact order of steps and the code are in [Owner approval](security/OWNER_APPROVAL.md#stop-everything).

## Stop one team

A team of helpers working on one goal has its own **Stop team** button: on the Helpers page (Teams section) and on the team's sheet over the phone chat. It asks once, then ends every helper of that team that is still working (the lead too, when the lead is a coding-agent session) and cancels the team's in-process runs. It takes back no permission and touches no other helper; for that, use Stop everything. The route is `POST /api/teams/{id}/stop`, owner-only, not served by Lite.
