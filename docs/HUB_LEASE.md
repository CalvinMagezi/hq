---
audience: server
order: 31
summary: "Which of the owner's devices leads HQ, and how a replaced leader is kept from acting."
updated: 2026-12-20
---

# Which device leads HQ: the hub term and lease

The owner's devices can each run HQ. Exactly one leads at a time. This page is how that is decided and
how everything else finds out. The code is the `hq-lease` crate; the design and the cases it was
drawn for are in the walk-away brief of 2026-12-20, section 9.2.

**Status:** the protocol, the fence and the table are built and tested with simulated devices. Nothing
starts the lease loop yet, so a hub behaves exactly as before (`Stance::Unclustered`). The edge
voter, the stable alias and the bridge service come in the next slices.

## The rules

- **Term.** A number that only goes up. A new leader claims the next one.
- **Lease.** A voter grants a term for 90 seconds, and only if no other node holds a live lease and
  the term is newer than any it promised. The leader renews every 20 seconds.
- **Voters.** The MacBook Pro, the Note 10+ and the edge. A lease needs two of three. The travelling
  phone can be elected but does not vote.
- **Stepping down.** A leader that has gone 60 seconds without a quorum stops acting as leader. That
  is 30 seconds before any voter can give the seat to someone else, so the old leader has stopped
  before the new one starts.
- **The owner's tap.** When no two voters are reachable, "take over on this phone" accepts one yes in
  place of two. Voters still refuse a seat whose lease is live, so a tap never pulls the seat from a
  leader the voters can still hear.
- **A planned switch** releases the seat first and the target claims it. The old leader does not ask
  for it back for 40 seconds.
- **Order of failover:** the MacBook Pro, the Note 10+. No automatic move back.

## The fence

A leader puts `_hq_term` in the params of every order that starts or steers work: `agent.spawn`,
`agent.resume`, `agent.send_text`, `agent.paste`, `agent.prompt`, `agent.send_keys`, `agent.answer`,
`host.exec`, `host.tool_run` and every `phone.*` except `phone.status`
(`hq_lease::is_fenced_method`). A host keeps the highest term it has seen in `<host dir>/hub-term`
and answers `stale_term` to a lower one. Reads, status and stopping are never fenced.

- An order with **no term** passes and changes nothing. A single hub, an older hub and a person at
  the command line send none. The cost: an old build that still thinks it leads is not fenced. A
  hub that is part of the cluster must be on a build that sends terms.
- A hub on **standby** sends none of the fenced orders: `not_leader`, from its own side.
- A host older than this change rejects `_hq_term` as an unknown parameter. Update the hosts
  (`host_update`) before turning the lease on.

## The table

`hub_term` (migration 237) is one row: the newest term this device's voter promised, who holds it,
and when (this device's own clock, milliseconds). A voter writes it before it says yes. It is on
`hq_db::hub_term::DEVICE_ONLY_TABLES`, the list a snapshot must never carry to another hub.

## Files

| What | Where |
|------|-------|
| Messages and the stream protocol (one JSON line each way, `hq/hub-lease/1`) | `crates/hq-lease/src/{proto,wire}.rs` |
| The voter and its stores (file, database) | `crates/hq-lease/src/{voter,store}.rs`, `crates/hq-db/src/hub_term.rs` |
| The proposer and the loop that runs it | `crates/hq-lease/src/{proposer,driver}.rs` |
| The fence on a host | `crates/hq-host/src/term_fence.rs` |
| The term on orders from the hub | `crates/hq-tools/src/agent_host/hub_term.rs` |

## How the devices talk (bridge)

`crates/hq-bridge/src/lease.rs` carries the lease between the home devices. A device runs a
loopback `LeaseListener` over its own voter record (`hub_term` in its vault database) and offers it
to paired peers as the named service `hub-lease`, listed for exactly the devices that are hub
candidates: any other paired device is told there is no such service. `PeerVoter` asks a paired
device through that service, and `EdgeVoter` asks the registered edge on `hq/hub-lease/1`. Both are
`VoterLink`s for `hq_lease::driver::spawn`, and a device that does not answer counts as no vote.
