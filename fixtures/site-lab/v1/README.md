# site-lab fixtures, version 1

Made-up samples that separate programs can be tested against before any of them talk to each
other. Nothing here describes a real place or person, and nothing here needs a network.

```sh
python3 fixtures/site-lab/v1/replay.py
```

It needs Python 3.9 or later and no packages. It checks every sample, replays the deliveries and
compares the results with the files under `expected`, then checks the manifests' digests.

## How to use it from another repository

1. Pin a commit of this repository in your test.
2. Feed the `deliveries` of each case to your adapter, in order.
3. Compare your answers and state with `farm/expected/` or `site/expected.json`.

Your adapter lives in your repository. `replay.py` is only the oracle for these files, so do not
build a service on it. Receipt names such as `rcpt-1-001` are this oracle's own. What matters is
that a resend gets the same receipt back.

Before the first consumer pins this version it may still be fixed in place. After that, a change of
meaning or a new field in a record is a new version in a new directory.

## The farm register (`farm/`, schema `site.milk.v1`)

One writer owns a register. Devices send it records, and it answers each one with a status and,
when the status is not `accepted` or `duplicate`, a reason.

| Status | Reason | Meaning |
| --- | --- | --- |
| `accepted` | | Stored before it was answered |
| `duplicate` | | Same ID and same content: the first receipt comes back, and nothing is counted twice |
| `pending` | `missing_predecessor` | A correction waiting for what it corrects. Applied when that arrives |
| `pending` | `unknown_major_version` | A newer format, kept as it came and not read |
| `pending` | `operator_not_authorised` | A new record from a removed operator, held for the site lead |
| `conflict` | `id_reused_with_different_content` | Set aside. The first content stays and the session needs review |
| `rejected` | `invalid_record`, `unknown_schema`, `wrong_register`, `self_correction`, `correction_changes_session` | Not stored |

- **Content** is compared as canonical JSON (RFC 8785): sorted keys, no spaces, whole numbers
  written without a decimal point. The digest is SHA-256 of that.
- **Time.** `observed_at` and `recorded_at` keep the offset the device wrote. The writer stores its
  own receipt time. A day is a calendar day in the register's `report_timezone`. A declared session
  belongs to its declared day. Doubtful clocks are flagged, and no clock ever decides which
  correction wins: the `corrects` chain does.
- **Corrections** carry a new ID, a reason and the ID they correct. Two corrections of the same
  record make it disputed: the last value nobody contested stays visible and leaves the total.
- **Sessions** are `confirmed`, `disputed`, `review` (a reused ID, or two entries where the register
  declares `one_total_per_session`) or `missing`. Only confirmed sessions are added up.
- **Days.** `confirmed_total_ml` is `null` when nothing is confirmed, which is not the same as `0`.
  `complete` is `true` only when every session of the day is confirmed, and `null` when the register
  expected none.
- **Writer epoch.** A restored or replacement writer uses a higher `writer_epoch`, so a receipt
  says which writer gave it.

Each case also carries `by_hand`, the totals worked out without the code, and `replay.py` fails if
the two disagree. `one_total_per_session` is a setting to confirm with whoever runs a register, not
a default to assume.

## The site samples (`site/`)

| File | What it holds |
| --- | --- |
| `world/*.ndjson` | `ekifo.ingest.v0` batches: a room, two proposed layouts, a corrected width, a withdrawn door width, an unmeasured height, two attachments of which one is missing |
| `snapshots/*.ndjson` | Three `complete` snapshots of one inventory source: an older one, a newer one and a smaller one |
| `scenario.json` | Delivery order, with two batches sent twice, and the snapshots out of order |
| `capabilities.json` | `hq.capability.v1` advertisements, one expired. Only the core fields are fixed here |
| `task-receipts.json` | A stale worker, a repeated result, a reused key and a cancelled task |
| `model-binding.json` | Model nodes bound to entities, one left unbound on purpose |
| `bundle.json` | A bundle for one receiver and six attempts to deliver it |
| `manifests/` | Path, digest, size and dependencies of the files above, by kind |

Ekifo's `ekifo ingest --source src:site-lab-fixture <file>` accepts the three batches. Its samples
are dated 2030, so ask about that time (for example `--valid-at 1898500000000000`). Ekifo's current
view answers `Unknown` for both the withdrawn and the never measured dimension; `expected.json`
tells them apart from the history. The batches are partial on purpose, because a `complete` batch
retracts everything it leaves out.

Whoever sends whole snapshots has to guard them: an older export is not forwarded, and one with
fewer records than the last waits for a person. Ekifo alone is not that guard. It accepts an older
snapshot that arrives late, which brings back the item the newer one had dropped, and it accepts a
smaller one, which retracts what is left out.

## Not decided yet

- How a disputed entry is settled, and who may settle it.
- How to void an entry or move one to another session.
- Whether a session really has one total. Confirm it with the operator before turning it on.
- Signing and sealing. `bundle.json` describes a bundle and reuses no format yet; real transfer
  should use the authenticated formats that already exist.

## Changing these files

Edit the cases or samples, then run `replay.py --write` and read the diff of every expected output
before committing it.
