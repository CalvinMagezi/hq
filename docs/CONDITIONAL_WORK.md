---
audience: owner
order: 92
summary: "Make a task wait for a measurement, see what that measurement would open up, and let an interrupted job go on without delivering twice."
updated: 2027-01-02
---

# Work that waits for something

Some work cannot start until you know a thing: a layout needs the height of a wall. Give the task
those needs and HQ keeps it out of the queue until they are recorded, tells you what each missing
one stands in front of, and takes the finished result once.

This adds rules to tasks and work leases. It starts nothing: agents still take work with
`task_next` and `task_claim`, and goals still start their own helpers.

## Commands

```bash
# Wait for a fact, and say what a device needs for the work
hq task job set PERSONAL-INBOX-001 --need r1/room.height --replay-safe \
  --requires '{"programs":["git"],"bytes":6000000}'

# What would each missing fact open? Give a name to ask about one
hq task unblocks
hq task unblocks r1/room.height

# Record it, revise it, or withdraw it
hq task job fact r1/room.height --revision reading-1 --source "tape, north wall"
hq task job fact r1/room.height --withdrawn --source "read from the wrong end"

# Why it waits, and what a next attempt could resume from
hq task job show PERSONAL-INBOX-001

# Which of your devices could take the jobs that can start now
hq task job plan my-declarations.json
```

Agents use the `task_job` and `task_unblocks` tools for the same, plus `checkpoint`, `result` and
`cancel`.

A helper HQ launched can call both tools, but asks you first each time. Your own chat does not ask:
they change nothing outside HQ's tasks.

## Facts

A fact is a name such as `r1/room.height`, a revision (the evidence's own id or version) and where
it came from. Only you, or your assistant acting for you, record one. A helper HQ launched cannot:
what it found goes on its task as a report. HQ does not read values: the evidence stays where it
is, and the revision says which version of it a result was made from.

## Who may hand in a result

Each claim on a job takes the next number, its fence.

| What arrives | Answer |
|--------------|--------|
| A result from the latest claim | `accepted`, linked to the task, which moves to review |
| The same key and digest again | `duplicate`, nothing attached twice |
| The same key with another digest | `conflict` |
| From a claim that someone has since replaced | `rejected`, `stale_fencing_token` |
| After a cancel, whether or not the worker heard of it | `rejected`, `cancelled` |
| Made from facts that changed since the claim | `rejected`, `inputs_changed` |

## Interruptions

- A job marked safe to repeat is offered again once its holder has been silent past its lease.
- One that is not (sending something, paying) waits for you: check what happened, then
  `hq task job reconcile <task> --retry` or `--happened`. No agent tool does this.
- A checkpoint says `resume` when it is in the same format and made from the same facts, otherwise
  `restart`. HQ keeps the reference and digest, not the file. Check the digest before using it.

## The dependency question

`unblocks` counts only what was declared: the facts a job names and task prerequisites
(`depends_on`, which already refuses a cycle). Tasks that share a vault note with one of them are
listed as a guess to confirm and never counted. A helper sees only the tasks it may read.

## Known limits

- A helper HQ launches on a waiting task is not stopped at launch. Goals do check before starting
  one.
- What a device needs is answered by the dry run (`docs/DEVICE_PLACEMENT.md`), not enforced when a
  task is claimed. Bytes are held for a claimed job only when its claim named the machine id as
  `host`, and only within one run of the dry run.
- A fact has one state on this HQ. Facts do not sync between two HQs, and nothing reads them from
  Ekifo yet: record the assertion id as the revision.
- A changed fact marks an accepted result `out_of_date`. Nothing is redone by itself.
- Not yet tried on real devices.
