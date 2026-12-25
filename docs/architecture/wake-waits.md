# Wake waits: work that waits for a computer

Some work needs a computer, not only the phone HQ runs on. When that computer is off, HQ parks the
work as a **wait** and wakes it with an event. Nothing polls.

## Parts

| Part | Where |
|------|-------|
| The table (`wake_waits`, migration 191): one row per wait, fired once | `crates/hq-db/src/wake_waits.rs` |
| `fire_host_up(db, host)`: claims the matching waits with one `UPDATE ... RETURNING`, raises one inbox reminder each | same file |
| The tool `wait_for_host` (`add`, `list`, `cancel`), with a recheck after the insert so a host that returns in between still fires | `crates/hq-tools/src/wake.rs` |
| The turn that carries the work on in the main chat | `crates/hq-web/src/parked_work_wake.rs` |
| Emitter 1: a paired machine opens a connection to this hub | `crates/hq-bridge/src/seen.rs` (`note_seen`) |
| Emitter 2: a host answers the session sweep | `session_supervisor/hosts.rs` (`watch_hosts`) |
| Sender on the computer: a hello when the host starts and when the machine wakes, which must get an HTTP answer from the hub, since the local forward listens even while the hub is out of reach | `crates/hq-cli/src/commands/host_hello.rs` |

## Limits worth knowing

- Only a paired computer that offers its gate can be waited for (the same set `host_list` shows
  from pairing). A host configured by hand has no event that says it came back, so `wait_for_host`
  refuses it and names the paired ones.
- Only an opened connection wakes a wait. The 60 second refresh of one that stayed open does not.
- `wait_for_host` is for HQ's own chat. A helper session is refused, and ten waits an hour is the cap.
- A reminder that cannot be raised puts its wait back; a claim that never became a reminder is
  handed out again after two minutes. Fired waits are dropped after thirty days.

## Why it fires once

`claim` flips `fired_at` in the same statement that returns the row, so two emitters seeing the same
event, or a restart in between, hand a wait to exactly one caller.

## The hello

The computer's forward to the hub dials the hub when something opens it. `host_hello` opens it once
at start and after a sleep (the wall clock jumps ahead of the monotonic one), so the hub learns the
machine is back without anything on the phone asking.

## Who carries the work on

A wait made from HQ's own chat is carried on by HQ: the web driver starts one turn in the
main chat with what was parked, and the inbox gets a note, not a request. That turn is the same kind
as the one an owner's answer starts: HQ wrote its prompt, it has no tool that changes HQ, a call that
needs a yes raises a card, and it starts tainted because the parked words were written by a model.

It only reminds, and the owner says go, when:

- another client made the wait (an agent over MCP, with or without its own key), or `remind_only` was set;
- the work was parked more than three days ago;
- six parked pieces already started by themselves today;
- the chat could not take the turn within six hours of the computer connecting;
- Stop everything was pressed.

## Adding another kind of wait

Add an event name next to `HOST_UP`, a `fire_*` that calls `claim`, and call it from where the event
happens. The table, the tool shape and the once-only guarantee stay the same.
