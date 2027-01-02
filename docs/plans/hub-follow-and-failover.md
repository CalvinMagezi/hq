# One HQ on two phones: follow, switch and fail over

Status: design of 2026-12-20, mostly built by 2026-12-22 (section 6 says what is and is not).
Unit tested only: apart from showing the other phone's HQ, nothing here has been run on two phones.

## Problem

The owner has two phones, the A32 and the Note 10+. The A32 holds HQ: the notes, the one chat, the
helpers, the reminders. The Note 10+ today is a second, separate HQ with an empty vault, so picking
it up shows nothing the owner knows. What the owner wants:

1. Open the Note 10+ and see the A32's HQ, the same notes, chat and devices.
2. Say "move HQ to the Note" and have it move.
3. If the phone holding HQ goes off or runs flat, the other one takes over without the owner
   doing anything, and the owner can see that it happened and what, if anything, was lost.

## Value

This is for one owner, so the measure is not users: it is how often HQ is simply not there. HQ on
a phone dies when the battery does, and the reminders, the helpers and the morning brief die with
it. Today the answer is "carry a charger". With this, the owner can leave one phone charging at
home and carry the other, or let either run flat, and HQ keeps going. It must add no daily steps:
setup is one approval on each phone, then nothing to remember.

## Words

- **Hub**: the one device running HQ (the daemon, the vault, the relays). One at a time.
- **Follower**: a phone whose app shows the hub's HQ over the bridge. It holds no HQ of its own
  while it follows.
- **Standby**: a follower that also keeps a recent copy of the hub's vault, so it can become the hub.
  Every follower is a standby once the copy exists.
- **Switch**: the owner moves the hub on purpose. **Failover**: the standby takes over because the
  hub went away.

## 1. Client against hub: what is new

Nothing new is needed for the screens. The Mac desktop app already shows a phone's HQ by a bridge
forward to the hub's `web` door on `127.0.0.1:47480`
(`crates/hq-desktop`, `docs/PAIRING.md`). The Note 10+ does the same:

- The app has a **follow file** (`files/follow`), one line: the paired device it follows. No file
  means "show my own HQ", which is today. The existing standby mode (`files/mode` not `active`,
  web only) is what the phone's own `hq` runs while it follows: no daemon, no relays, no
  scheduler, so two HQs can never act at once.
- `WebHost` takes its origin from the follow file: the local port, or the forward's port. The
  page's sign-in is the hub's, handed over when the owner approved the follow.
- The hub already offers `web` to paired devices; the one thing a follower lacks is the sign-in.
  The hub hands over its web token as a small service, `hub-follow`
  (`crates/hq-bridge/src/follow.rs`), offered to the peers the owner named and to nobody else, the
  same way `hub-lease` is. This replaced an earlier idea of a new role in `hq/setup/1`: a new role
  would have been read as a machine by every `!is_hub()` check in setup. The owner names the peer
  once (a card writes `bridge.followers`, slice 3b). Removing a follower stops new asks; the token
  it already holds is ended by turning the token over, as for any lost device.

Hub-only first: while the hub is up, the follower needs no copy of anything. That is already the
whole of goal 1.

## 2. Switching the address

The follow file is the only switch. "Show the A32's HQ on this phone" writes it; "show this
phone's own HQ" removes it. The bridge forward is named in the config the app already writes
(`bridge.forwards`, service `web`), so a switch is: write the file, restart the child once. A
follower that cannot reach its hub shows the existing gone page in plain words ("The A32 is not
answering. Taking over in 2 minutes unless you say no") and never an empty HQ.

## 3. How notes and state follow the primary

Not live replication. Live two-way sync of a SQLite vault is the hard problem this project has
avoided on purpose (`HUB-2`), and one writer at a time makes it unnecessary.

The standby keeps a **warm copy**: the hub's encrypted backup, pulled over the bridge on a rhythm.
The pieces exist: `hq-backup` (sealed, checked, restorable on a phone) and `hq backup pull`.

- **Rhythm.** Every 15 minutes while anything changed, only on Wi-Fi or a charger, plus one last
  copy at every switch and at every "last words" (below). The copy is the whole backup at first;
  a cheaper delta is a later slice and is worth doing only if the measured size says so.
  As built, the standby asks the hub for a newer copy before it pulls (`POST /backup/fresh`,
  `docs/BACKUP.md`), and the hub makes one when what it holds is older than 30 minutes (2 hours on
  battery) and it is not spending mobile data.
- **Key.** The seven backup words, typed once on the standby and kept in its Keystore. Without
  them a copy is unreadable, so a lost standby leaks nothing.
- **Loss window.** At most the last rhythm, shown in plain words after a failover ("HQ moved to the
  A32. Its copy was 9 minutes old, so a note or two from the last 9 minutes may be missing"). A
  planned switch loses nothing: the last copy is taken after the hub stops writing.
- **Device-only rows** (`hq_db::hub_term::DEVICE_ONLY_TABLES`, the machine registry's own device
  row, sign-ins that never travel in a backup) are not carried. After a restore the new hub signs
  in to what it needs again; a backup never carries a sign-in, so the owner may see one card.
- **The old hub comes back.** It does not take the seat back (`HUB_LEASE.md`: no automatic move
  back). It sees a higher term, turns its HQ down, takes one last backup of its own vault (never
  merged, so a note written only there can be found by hand) and shows the new hub. As built
  (`bridge_moved.rs`), the term is a claim the new hub makes when it takes over, and the old hub
  asks for it 15 seconds after its bridge starts and every 2 minutes after. Nothing expires, so a
  hub that hears nothing keeps running. The take-over also puts the new hub's own pairings back
  into the restored database, without which the two phones would no longer know each other.

### Live copy

The warm copy is a whole backup, so it moves rarely. A named standby also keeps a **live copy**
(2026-12-26): a plain folder laid out as a vault, refreshed every minute with only what changed.

- **Who.** `bridge.standbys` on the hub lists the devices that may keep one. On a phone hub the
  owner adds one in Pair a device, "Let it keep a copy of HQ", which asks first. The copy can be
  read on that device without the backup words, so following is not enough to be listed. A computer also
  sets `bridge.standby_of` to the hub's id; a phone keeps a copy of whichever hub it shows.
- **What.** The vault's files (the same ones a backup takes) and the database, in 4 KiB chunks. The
  hub reads the database's pages inside one read transaction (`sqlite_dbpage`), so the copy is a
  database that existed, including what still sits in its log. Config, keys and sign-ins are not
  copied.
- **How.** The standby sends the id of what it holds; the hub answers with the chunks that differ,
  at most 8 MiB a round (`hq_backup::mirror`, carried as the service `hub-replica`). Rounds are set
  aside until one says it is complete, so a cut connection leaves the last whole copy.
- **Data.** A hub on mobile data sends nothing unless `backup.warm_mobile_hours` is above 0, and
  then one catch-up that often.
- **Where.** `standby-copy/` beside the config file, closed to HQ's agents on that machine.
  `hq bridge standby` says how old it is, on either end.
- **Ending it.** Taking a device off the list stops new copies. What it already holds stays until
  the folder is deleted there, so a lost device is covered by its screen lock and disk encryption.

Measured on an x86 build machine with a 205 MB database and 3,000 notes: the first copy is 26
rounds in 7 seconds of work, an idle ask takes 30 ms, and one new row sends 6 KB.

**Taking over from it (a phone).** "Make this phone the HQ" uses the live copy when it is a whole
copy of the phone being shown and no older than the newest backup held. No words are typed. The
engine writes it out as a new vault (`hq bridge standby --export <folder>`), checking every chunk
against what the hub sent and the database's integrity, and refusing a database from a newer HQ.
Then the same steps as before: keep this phone's pairings, claim the next term, put the vault in
place. A planned move still asks the old phone to let go and uses its backup, with the words.
A computer can write its copy out the same way, but nothing on it starts HQ from there yet.

**What travels beside the copy.** Two settings live in the hub's config and not in the vault, and
losing either would open what the owner had closed: `egress.rules` (which providers may read a
folder) and `agent_host.sandbox.strict_paths`. The hub sends them with the copy
(`hq_cli` `bridge_carried.rs`), and a take-over adds them to the new hub's config, only ever
narrowing who may read. No grant, key or token travels this way.

**Protection after a move.** A take-over from the live copy lets the old hub keep a copy of the new
one (`hq bridge take-over --keep-copy`), since the owner had set the two up to protect each other;
the dialog says so. Once the old phone is back and has stepped aside, it follows the new hub and its
copy starts again.

**Not carried.** The Lockbox (logins, keys, tool sign-ins) is sealed to the phone it is on. The
app's stored AI and chat keys are in that phone's Keystore. Other settings, the backup key among
them, are the new phone's own. The take-over dialog says the first, and says when this phone has no
AI key of its own.

### What a copy cannot know

A copy is as old as its last round. The owner may have disconnected an app, or revoked or paused an
agent key, after that, and a database made from the copy still says it is welcome. So **every database
made from a copy holds what it lets in** (`hq_db::copy_hold`): each connected app, agent key and key
for an app that reads notes (`docs/APP_NOTES.md`), whether it came from `hq restore`, the words
take-over or the live copy.

- A held connection's access tokens are refused, and a refresh is answered `503
  temporarily_unavailable`, not `invalid_grant`, so the app keeps its token and tries again. A held
  agent key reads as paused.
- The owner turns each one back on (Activity, Who can get in; Pair a device on a phone; `hq
  connector resume <id>`). One the owner had disconnected stays off by doing nothing, and can be
  disconnected there for good.
- A key for an app that reads notes is not turned back on. The owner removes it and makes a new one.
- Turning one back on does not bring back extra permission it had (a full pass, a desk grant, reading
  a computer, an approval not yet used). Those are asked for again.
- A connection made after the copy is not in it at all, so the app is connected again.
- A planned move is the one case with nothing to guess: the old hub let go before the copy was
  taken. The app runs `hq bridge take-over --planned`, which lifts the holds this restore put on.
  A hold left over from an earlier restore and never answered stays.

**Why not carry the changes instead.** Two other ways were weighed. Sending each connect and revoke
to the standby as it happens, and keeping an ordered log of changes that the standby replays, both
narrow the window but neither closes it: when the hub is cut off or dies, a change made on it may
never arrive, and the standby cannot tell "nothing changed" from "I did not hear". Both also need a
new channel, an order between two writers and a catch-up after restarts. Holding needs none of that,
works the same after an interruption or a restart, and errs toward refusing. Its cost is one tap per
connection after an unplanned move, which is rare.

The old hub is not asked to reconcile when it returns: its database is set aside as before, and what
the owner decided last on the new hub stands.

**Standing permissions are ended, not held.** Learned approval rules, command, folder and sandbox
grants, job cards, charters, skip permissions, computer-reading and desk grants, full passes, trusted
and always-fetched sites, unused approvals and sandbox-off approvals are all cleared by the same step
(`copy_reset`), and HQ asks again when it needs one. There is no button to turn them back on: giving
one again is the ordinary card. A planned move keeps them. Web sign-ins, pairings (replaced by the
take-over anyway) and helpers' own tokens are left as they were.

## 4. How failover decides

Inputs are what already exists: the lease (`hq-lease`: term, 90 second lease, voters), and the
phone's state in the machine registry's one shape (`MachineFacts`: battery, charger, heat,
network). A pure function, `hq_lease::failover::decide`, takes those and answers with one of:
stay, hand over now, take over now, ask the owner, or wait. It has no clock and no network, so it
is tested with a table.

| What the standby sees | Answer |
|---|---|
| Hub's battery 15% or less, not charging, standby is above 40% or charging | **Hand over now.** The hub takes a last copy, releases the seat, the standby claims it. Nothing lost |
| Hub says "last words" (shutting down, or battery 5% or less) and then goes quiet | **Take over now.** The hub released the seat itself, so there is nothing to wait for |
| Hub silent, lease lapsed, and a tie-breaker (the Mac, else the edge) votes yes | **Take over now**, 2 of 3 as `HUB_LEASE.md` says |
| Hub silent, lease lapsed, no tie-breaker reachable | **Ask the owner**, one tap, after 3 minutes. The tap is the existing quorum-of-one take-over |
| Hub silent but the standby itself is below 10% off charger | **Wait.** Taking a seat it cannot hold would be worse |
| Hub is up | **Stay** |

While "take over by itself" is off (section 5), every row that moves HQ becomes "ask the owner"
instead, with the same reason on the card.

A hub with no tie-breaker keeps leading when its partner phone is unreachable. Only taking over is
gated, so a phone that is merely out of range of the other never loses HQ. The term fence
(`_hq_term`) already stops a stale hub from steering helpers, so the worst case of a wrong
take-over is a second vault that must be looked at by hand, not two HQs acting at once.

Both phones should report battery and charger on change, not only on a rhythm. The hub now
reads a peer phone's facts on a rhythm (`crates/hq-tools/src/machines/pulled.rs`); a push on
change is still a prerequisite for the first two rows.

## 5. What the owner approves

Everything else is automatic. Four approvals, each once:

1. Pair the phones (exists) and approve "follow" on the hub (one card).
2. Type the backup words on the standby (once). Not needed on a standby with a live copy.
3. Turn on "take over by itself" on the standby (a switch, off until the owner turns it on; "ask
   me first" is the default). The owner's own take-over tap and "move HQ to the Note" always work.
4. The relay. Phones on one Wi-Fi reach each other direct. Away from home they need a relay, and
   which one is the owner's choice (`--relay auto` follows the edge, else the relay the peers
   share). No third party sees more than encrypted bytes, and nothing here sends vault content to
   a model provider or any service.

"Move HQ to the Note" is a button on the Note ("Move HQ to this phone"). The chat tool
(`hub_switch`) is not built: the backup words have to be typed on the Note either way.

## 6. Slices

Each is one pull request and ends green on its own. Android pull requests are compiled in CI only
and wait for the owner's card.

1. **This design.**
2. **Failover rules**: `hq_lease::failover::decide` and its table of tests. No wiring.
3. **The `hub-follow` service**: the hub hands a named follower its web sign-in. Rust, loopback
   tested with real endpoints. Then 3b: `bridge.followers` in config, the owner card that names a
   peer, and `hq bridge run` offering the service.
4. **Android follow file**: `WebHost` origin, the standby child, a "Show the A32's HQ" row in paired
   devices. CI-compiled only.
5. **Phone reports its facts** (battery, charger, network) to the hub on change; a route that
   calls `record_device_facts`. Android and Rust.
6. **Warm copy**: the standby pulls the backup on the rhythm and keeps the last good one; the words
   screen. Android and Rust.
7. **Start the lease loop** from config (`hq bridge run`), with the hub and standby set as voters,
   and the failover rules driving it; the plain-words card after a move.
8. **`hub_switch`**: the planned switch, end to end.

Built so far (unit tested only, nothing run on the two phones except slices 3 and 4): 1 to 4;
5 as `hub-state` (the bridge service and the app's power file, no route into `machines`);
6 as `warm_pull`, the hub's fresh copy on request, the app's rhythm and "Make this phone the HQ";
8 as `hub-handover` and "Move HQ to this phone". Slice 7 is built in part: the follower asks the hub
every 20 seconds and notifies the owner when a move is called for (`bridge_watch.rs`), and a phone
that was taken over from steps aside (`bridge_moved.rs`).

The live copy (section 3) is built: `bridge.standbys`, `bridge.standby_of`, `hq bridge standby`.

Taking over from the live copy is built for phones (2026-12-26), unit and loopback tested.

Not built: the lease loop on phones, the Mac or edge as tie-breaker, "take over by itself", the chat
tool, and re-pairing the computers (they are paired with the old hub, so after a move they reach the
new one only once paired with it). The lease loop was left out on purpose for two phones: it steps a
leader down when it cannot reach two voters, which would stop a lone phone's helpers, against
section 4. "Take over by itself" needs no words on a standby with a live copy; without one it needs them kept
there.

Slices 3 and 4 alone deliver goal 1. Slices 5 to 8 deliver goals 2 and 3.

## 7. Drills the owner runs on the two phones

None of these can run in the cloud. Each says what to do and what should happen.

1. **Follow.** Pair the Note to the A32, approve "follow" on the A32, open HQ on the Note. It shows
   the A32's chat and notes. Write a note on the Note; it appears on the A32.
2. **Away from home.** Turn Wi-Fi off on the Note. It still shows the A32's HQ through the relay,
   or says plainly that it cannot reach it.
3. **Copy age.** Leave the Note showing the A32 on Wi-Fi for an hour, then read the copy line in
   Pair a device. It is under 45 minutes old. With the A32 on mobile data, no new copy is made and
   the line says why.
4. **Planned move and back.** On the Note, "Move HQ to this phone". The Note becomes the hub and the
   A32 shows it. No note written before the move is missing. Then move it back from the A32.
5. **Power off.** Switch the A32 off. Within about 3 minutes the Note says it has not answered. Tap
   the notice, "Make this phone the HQ". With the Note listed in the A32's `bridge.standbys` it asks
   for no words and says the copy is a minute or so old; otherwise type the words. HQ runs on the
   Note.
6. **Comes back.** Turn the A32 on. Within about 2 minutes it says HQ now runs on the other phone,
   turns its own HQ down and shows the Note's. No reminder arrives twice after that.
7. **Low battery.** Unplug the hub and drain it to 15%. The other phone says to move HQ.

Record battery drain per hour on each phone while following and while hub, and the size and time
of one warm copy, so the rhythm in section 3 is set from numbers.
