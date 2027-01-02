---
audience: owner
order: 10
summary: "Save everything HQ holds in one encrypted file and bring it back on another device."
updated: 2026-12-29
---

# Backup and restore

`hq backup` writes one encrypted file holding your vault's notes, a consistent copy of its
database and, if you ask, your config. `hq restore` brings it back into a new folder. It needs no
network and runs no other program, so it is built to behave the same on a server, a laptop and a
phone. The tests run on macOS and, in CI, on Linux. The Android build and the cost of the backup
words have been run on one phone by hand: see `docs/plans/backup-on-phone-findings.md`. A restore
from words on a second physical phone has not been measured yet.

## Why this exists

The vault is your notes and your tasks. If the only copy lives on one machine, losing that machine
loses it. The updater keeps a few database snapshots before each update, on the same machine, and
that is not a backup. This is.

## The short version

```bash
hq backup keygen ~/hq-backup.key          # once; keep a copy somewhere else too
hq backup create --out ~/backups --key-file ~/hq-backup.key
hq backup verify ~/backups/hq-backup-20261020T101137Z.hqbak --key-file ~/hq-backup.key
hq restore ~/backups/hq-backup-20261020T101137Z.hqbak --into ~/restored-vault --key-file ~/hq-backup.key
HQ_VAULT_PATH=~/restored-vault hq status
hq backup status                          # when scheduled backups are on: did the last one work?
```

- `--out` is a file to create (its name ends `.hqbak`), or a folder, which is made if it is not
  there yet, and then the file is named `hq-backup-<UTC time>.hqbak`. An existing backup is never
  overwritten.
- Before a backup gets its final name, `create` reads it back and checks it, and removes it if that
  fails. Skip that with `--no-verify`. It exits with an error, after writing the file and listing
  what is missing, if some files or folders could not be read: that backup is incomplete.
- `restore` goes into a new or empty folder and refuses anything else. Nothing is put in the
  target until the whole backup has been read and checked, so a restore that fails the checks
  leaves the target as it was. (If the path was new and its parent folders did not exist, those
  stay. Moving the checked vault into an existing empty folder is a series of renames; if one
  fails the error says so and the folder is emptied by hand.)

## Keys

A backup is sealed with a key. Two ways to make one:

| | How | Good for |
|---|---|---|
| Key file | `hq backup keygen FILE` writes 64 hex characters, readable only by you | Anything automatic, and the stronger choice: nothing to guess |
| Backup words | `hq backup phrase --key-out FILE` makes seven words and the key file for them; open with `--phrase-file FILE` (first line) | A phone, or anyone who must be able to restore from a piece of paper. See "Backup words" |
| Passphrase | `--passphrase-file FILE` (first line) or `--passphrase-env` (`HQ_BACKUP_PASSPHRASE`) | Something you can remember. At least 10 characters. It never goes on the command line, where other users could see it |

Name one of `--key-file`, `--phrase-file`, `--passphrase-file` or `--passphrase-env`. With none named, `backup.key_file` from the config is used. A key file must be a plain
file (not a link) owned by you, with no group or world access; otherwise it is refused.

The configured `backup.key_file` is masked from the agent's bash sandbox (it reads as empty) and
denied to the file tools, like `config.yaml` itself: with the key, a command could open a backup
made with `include_config` and write the config back out with `--config-out`. So `hq backup` and
`hq restore` with that key work from your own terminal, not from inside an agent's shell. A key
or passphrase file you name only on the command line is not known to HQ and is not covered.

**Keep a copy of the key somewhere other than the machine that holds the backups**, such as a
password manager. Without it a backup cannot be opened, and nobody, including the HQ authors, can
recover it. Anyone who has both the key and a backup can read the backup.

## Backup words

```bash
hq backup phrase --key-out ~/hq-backup.key        # prints the seven words, once
hq backup create --out ~/backups --key-file ~/hq-backup.key
(umask 077; cat > words.txt)                     # type the seven words, then Ctrl-D
hq restore FILE --into DIR --phrase-file words.txt
```

`hq backup phrase` writes the key file (it never replaces one), then prints the words as the only
line on standard output and a one-line warning on standard error. Nothing else is printed on
standard output, and the words are never written to a log or a file. If the words cannot be
written to standard output, the key file it just made is removed, so no key exists whose words
nobody saw. `--phrase-file` reads the first line of a private file (the same rules as a key file);
a bad phrase is reported by the position of the word, never by the word.

Seven words, generated by HQ and never chosen by a person, make a key. The
words come from the EFF short word list 1 (1,296 words, about 72 bits for seven), drawn from the
operating system's random source with no bias. The key is made with Argon2id under a fixed salt and
a fixed cost, and is the same kind of secret as a key file: an archive sealed with the key file
that `hq backup phrase` writes opens with `--phrase-file`, and nothing in the archive format
changes. A fixed salt is safe only for phrases HQ generated: free text is refused, but any seven
listed words are accepted, so **a hand-picked phrase is weak** (one repeated word, or a favourite
line of a song, can be guessed): always use the words `hq backup phrase` made. Capitals, extra spaces and hyphens between words are
ignored (the list word `yo-yo` keeps its own hyphen). A word that is not on the list is reported by
its position, never by the word. A wrong phrase is the usual "the passphrase or key is wrong" error.

**Nobody can recover lost words, not even the HQ authors.** Without them, and without the key file
they made, a backup cannot be opened.

- The derivation is version 1 and a test pins its output. Changing the salt, the cost or the list
  would make every existing phrase open nothing, so a new scheme gets a new version instead.
- The Argon2 cost (64 MiB, 3 passes, 1 lane) was checked on a mid-range Android 13 phone, where it
  takes under a second (`docs/plans/backup-on-phone-findings.md`). Restoring with words on a
  second physical phone has not been measured.
- Word list: "EFF's Short Wordlist #1", Electronic Frontier Foundation, from
  <https://www.eff.org/files/2016/09/08/eff_short_wordlist_1.txt>, licensed
  [CC BY 3.0 US](https://creativecommons.org/licenses/by/3.0/us/). It is bundled unchanged, with
  its dice numbers, in `crates/hq-backup/src/eff_short_wordlist_1.txt`; a test pins its SHA-256.

## Scheduled backups

Off by default. In `config.yaml`:

```yaml
backup:
  enabled: true
  dir: /path/to/backups        # outside the vault
  key_file: /path/to/hq-backup.key
  every_hours: 24
  keep: 7                      # the newest 7 are kept, older ones are deleted
  include_config: false
  warm_mobile_hours: 0         # copies for a standby phone on mobile data, see below
```

A scheduled backup uses the key file only, so no secret sits in the config. The daemon checks
hourly and acts only when the newest backup in `dir` is older than `every_hours`. The backup runs
in the background, one at a time, so a big vault never holds up the daemon's other work; how it
went is written to `backup-status.json` in `dir` and shown by `hq backup status` (a failure
before any backup was tried, such as a missing key file or a setting that is not allowed, is
recorded there too once the backup folder exists; a folder that cannot be made is only logged),
and a failure is also logged. A backup that could not read some files or folders (they belong to
another user, say) is marked INCOMPLETE and fails the status, and then no complete backup is
deleted: a permissions problem must not wear away the good copies. The next backup replaces an
incomplete one, so they do not pile up. After each new backup it deletes all but the newest `keep`. It only ever deletes
files named exactly like backups, never the one it just wrote, and never lists a name dated more
than a day ahead (a clock that was wrong, or a file put there by someone else). An unfinished
`.partial` file left by a run that died is removed after a day.

### Copies for a standby phone

A phone that stands by to take over HQ (`docs/plans/hub-follow-and-failover.md`) does not wait for
the daily backup: before it pulls, it asks HQ for a newer copy (`POST /backup/fresh`, owner sign-in
only). HQ makes one only when the newest is old enough:

| This phone | A new copy at most every |
|---|---|
| on a charger, or at 20% or less | 30 minutes |
| on battery | 2 hours |
| on mobile data, or cannot tell its network | never, unless `warm_mobile_hours` is set |

The copy is written to `dir/fresh/`, where only one is kept, so it never pushes a scheduled backup
out of `keep`. It uses the same key. Each copy is a whole backup, so on mobile data it costs what a
backup weighs; `hq backup status` and the folder show the size. To allow one there every six hours:

```yaml
backup:
  warm_mobile_hours: 6
```

### Being told when there is no backup

HQ says so when the vault has no backup or the newest one is more than two days old, in three
places, all from the backup folder and the last recorded run alone (no model, no network, nothing
is changed):

- `hq doctor` has a Backup section: `warn` for a gap, `ok` with the newest backup's age otherwise.
  A gap is a warning, not a failure.
- A weekly inbox item ("No backup is set up", "Last backup 5 days ago"), shown on your own devices
  only and never pushed. Off with `daemon.backup_digest: false`. It stays quiet while a recent
  backup exists.
- One pill a week in the "what needs you now" strip above the chat, after due tasks and things
  waiting on you. Dismiss it and it stays away for that week.

"No backup" means `backup.dir` is not set, or it is set, `backup.enabled` is off and the folder
holds no backup. A folder with a recent backup made by hand counts as fine. Switching backups on
still needs a key file and a place for the files, which stay your choice; HQ will not do it for you.

A backup that stays on the machine it protects is not much of a backup. Copy `dir` somewhere else:
another computer, a cloud drive, a USB stick. The files are encrypted, so where they go is your
choice. HQ does not upload them.

## On the phone

Settings, Backup, "Turn on backups" does what the section above describes, with nothing typed by
hand:

1. HQ makes seven backup words and the key they stand for (`hq backup phrase --key-out`). The app
   shows the words once, asks for two of them back by position, and only then writes the key to
   `hqhome/backup.key` and the `backup:` block to `config.yaml`. Leaving before that deletes the
   new key, so no backup is ever sealed with words nobody wrote down. The words are never stored,
   and the screen is kept out of screenshots.
2. The daily task makes an encrypted backup into `files/backups` and keeps the newest two there.
   The phone keeps few on purpose: the folder below holds the history.
3. "Choose a folder" opens the system's folder picker once. The right to write there is kept, and
   each new backup is copied into the folder as the same encrypted file, which keeps the newest
   seven. The copy goes in under a `.partial` name and is renamed only when the folder reports the
   whole size, so a copy cut short by a kill, a full card or a pulled cable never has a backup's
   name and never pushes a good one out. Only `hq-backup-<time>.hqbak` names are ever deleted.
4. A copy runs when the folder is chosen, when Settings opens and about once an hour while the hub
   runs. It waits while the battery is under 15% and not charging, and it is refused when the
   folder reports less room than the file needs. A backup that `hq` called incomplete is not
   copied in place of a good one.
5. When nothing has reached a place off the phone for a week, the Backup card turns amber and a
   notice says so, at most every three days. A folder on the phone's own storage does not count
   as off the phone. If backups were turned on and no folder was ever chosen, the week counts from
   the day they were turned on.

A scheduled backup is not tried when the disk has less free space than the vault's size plus
200 MB. The status file then says how much is short, and no older backup is deleted.

To restore on a new phone: First run, "Restore from a backup", pick the copy, "Use the words".
Nobody can recover lost words. `crates/hq-cli/tests/fixtures/config/phone-backup-on.yaml` is what
the app writes; a Rust test makes a backup from it, copies the file the way the app does, and
restores it with the words alone. What has not been tried is in
`docs/techdebt/phone-backup-not-run-on-a-phone.md`.

## Keeping the copies on a computer

The phone makes the backup, and a backup that stays on the phone is lost with it. A computer paired
with the phone (`hq bridge join`) can pull each new copy:

```bash
hq backup pull --into ~/.hq/backups/phone-vault --key-file ~/hq-backup.key
```

- It asks the hub for its newest backup, downloads it to a `.partial` file (a cut transfer carries
  on from where it stopped), and only when the whole file is there and, with a key named or
  `backup.key_file` set, it opens and checks, does it get the name of a backup. A copy that does not
  open is deleted and the run is recorded as failed. With no key it keeps the file and says it was
  not checked.
- The copy keeps the time the hub wrote it, so `hq doctor` and `hq backup status` report the real
  age of the newest backup, not the time of the pull.
- It keeps the newest `--keep` (7) copies and deletes only files named like backups, after the new
  one is in place. It writes `backup-status.json` in the folder, in the same form a scheduled
  backup does. Set `backup.dir` to that folder (leave `backup.enabled` off: that switch is for
  making backups of this machine's own vault) and the status and doctor lines read it.
- The hub serves the file at `/backup/latest` and `/backup/file/<name>` only to the web token or,
  through the paired-devices door, the own key of a computer that has full access or that you named
  in `bridge.standbys`. It is the sealed file, never the key. Give the computer full access on the
  phone (Settings, then Computers and tools) before you run `hq backup pull` on it.
- The key stays with you. Put the same key file, or the seven words in a private file
  (`--phrase-file`), on the computer and nowhere else the backups are.
- To run it every hour, add `--schedule` to the same command (`hq backup pull --schedule --into
  ~/hq-backups --key-file ~/hq-backup.key`). On a Mac that writes a login job
  (`com.hq.backup-pull`, log in `~/Library/Logs/hq-backup-pull.log`) and pulls now; it refuses a
  folder under Documents, Desktop or Downloads, which login jobs cannot read. Elsewhere it prints
  the cron line to add. The job exits quickly with "Already have" when nothing is new.
- **If the pulls stop.** Each ask for the newest backup leaves a marker (`.last-pulled`) in the
  phone's backup folder. When a computer has pulled before, the last ask was more than three days
  ago and newer backups exist, the weekly backup check puts one inbox item on the phone, "A computer
  stopped copying backups", for as long as the gap lasts. A phone no computer has ever pulled from
  gets no such item.

## A copy in your Kibiina circle

A computer that pulls the backup can also keep it in your
[Kibiina](https://github.com/CalvinMagezi/kibiina) circle, so your other devices hold a copy,
including one you keep somewhere else. No company is involved and no server is needed. Kibiina is
a separate program and is experimental, so it is one more copy, never the only one.

Install Kibiina on the computer and make or join a circle first (`kibiina setup`), then add
`--circle` to the pull:

```bash
hq backup pull --schedule --circle --into ~/hq-backups --key-file ~/hq-backup.key
```

After each pull, HQ puts the newest copy at `circle/hq-backup/hq-latest.hqbak` inside the pull
folder and runs `kibiina keep`, `kibiina sync`, `kibiina status --json --probe` and `kibiina tidy`.
The file is the sealed backup as it is. The key never goes with it.

It says your circle has the copy only when a keeper or shared folder answers and nothing is waiting
to be sent to it. That is not the same as a tested restore: `kibiina check-copy` reads the copy
back, and the steps below are the restore.

- **A newer copy goes to the circle once a week** (`--circle-every-days 1` for every day, `0` for
  every new one). Each copy travels whole, because a sealed backup is all new bytes every time.
- **Old copies take room until you free it.** On the device that holds the shared folder or hub,
  `kibiina sweep` says how much older versions take and `kibiina sweep --yes` removes them, keeping
  the newest three and the last two weeks.
- **If it cannot send**, the pull still keeps its copy, the command fails and
  `hq backup status` says why. The next run tries again.
- Use one computer for this. Two of them would write the same file in turn.
- A hub takes at most 200 MB of files in 30 days from a device that is not an admin, so make this
  computer an admin of the circle.

To get it back on another device in the circle:

```bash
kibiina sync
kibiina fetch ~/from-circle
hq restore ~/from-circle/hq-backup/hq-latest.hqbak --into ~/restored-vault --phrase-file words.txt
```

If every device in the circle is gone too but its hub or shared folder survives, you need Kibiina's
eight words to get the circle back (`kibiina restore`), and then HQ's backup words or key file to
open the copy. Keep both.

## What is in a backup

- The vault's files, except logs, HQ's own lock files (`.daemon-lock`, `bot.lock` and the like,
  outside `Notebooks/`), other backups and the database files themselves. Anything under
  `Notebooks/` is yours and is kept, a `Cargo.lock` included.
- A consistent snapshot of the database, taken with SQLite's own `VACUUM INTO` so that writes
  happening at that moment cannot tear it.
- The vault's folders, empty ones included, because HQ expects some of them to exist.
- `config.yaml`, only with `--include-config` (or `backup.include_config`). It holds API keys and
  tokens, so it is off by default and is restored only to a path you name with `--config-out`.
- A manifest listing every file with its size and SHA-256.

Some keys live in the vault, so every backup holds them even without `--include-config`. Anyone
who can open a backup has them, which is why it is encrypted and why its key or passphrase needs
the same care as the server:

- the Web Push signing key (`_data/web_push_vapid.p8`), which lets its holder send notifications
  to every browser and phone subscribed to this HQ, and the subscriptions themselves (each
  browser's push address and its encryption secrets, in the database);
- the claude.ai connector's TLS state (`_data/connector_tls/`): the certificate's private key and
  the ACME account key that can order or revoke certificates for its name;
- on a machine paired to a hub, the per-device MCP key the hub gave it (`bridge_setup.mcp_key` in
  the database). If you gave that computer full access, the key opens the hub's `/mcp` with the
  owner's full scope through the paired-devices door. Revoke the pairing (`hq bridge revoke`) if a
  backup is lost.

Web sign-in tokens, the connector's grants and a hub's device keys are stored only as hashes, and
the approval signing key and the bridge's own key live outside the vault (beside the config, and
in `~/.hq/bridge`), so a backup holds none of them in usable form.

Left out, and listed in the report and the manifest: symbolic links, files that are not plain
files, files or folders this user cannot read, files that are removed or replaced while the
backup runs, and any path a restore would refuse (more than 63 folders deep, or over 4096 bytes).
Never backed up, wherever they are: files ending `.hqbak` or `.hqbak.partial`, and folders named
`.hq-restore-...`. File modes are not kept: restored files are readable by you only, and an
executable bit is lost. A note being rewritten while the backup runs is taken only once it has been quiet for
a second; one that never settles is left out and listed rather than caught half written.

While it runs, a backup keeps plaintext (the database snapshot, and files over 8 MB held for the
quiet check) in a private folder with a random name in the system's temporary folder (`TMPDIR`
moves it), or beside the backup if that folder cannot be used or is too small for what this
vault needs. It is removed when the backup ends. One left by a run that was killed is removed by
the next backup or verify once it is a day old; until then it holds the database in the clear
(readable only by you). Nothing unencrypted is written to the backup folder in the normal case.

## Restoring

```bash
hq restore FILE --into DIR [--key-file F | --phrase-file F | --passphrase-file F | --passphrase-env] [--config-out PATH] [--no-reindex] [--max-size-gib N]
```

Exit codes: 0 on success; **3** when the key, words or passphrase do not open the first part of the
backup. Damage there looks exactly the same, and a small backup is all first part, so 3 means "wrong
words or a damaged file". 1 is every other failure,
including a typed word that is not on the list, which is reported by its position. A program driving
`hq restore`, such as the phone app, can tell "wrong words" from the rest.

**Connected apps and agent keys come back on hold.** A backup cannot know what you disconnected after
it was made, so a restored HQ refuses every connection and agent key until you turn it back on
(Activity, **Who can get in**, or `hq connector resume <id>`). The restore says how many are held.

**Standing permissions are cleared.** For the same reason, the rules you let HQ follow without asking,
folder, command and sandbox grants, passes, and trusted sites are ended by a restore, and HQ asks
again when it needs one. Web sign-ins are restored as they were.

The restore is checked before anything is put in place:

1. Every part of the file is authenticated, and the whole stream is read to its end.
2. Every entry name is checked (no `..`, no absolute paths, no links), with limits on the number
   of entries and the total size, then each file's hash is compared with the manifest, and the
   manifest with the files actually present.
3. The stream holds nothing HQ never writes (no PAX or sparse records, no name longer than a
   path), so a hostile file cannot make the reader buffer gigabytes.
4. The database passes SQLite's integrity check, and is refused if it comes from a newer HQ than
   this one (a migration number above any this build has). Update HQ and try again.
5. Only then does the vault appear: in one rename when the target is a new folder, or moved in
   (the checked copy, item by item) when it is an existing empty one, such as a mount point or the
   current folder. It is readable only by you. A config file, if you named a place for it, is
   written last and never replaces a file; if that fails you get a warning, not an undone
   restore. The search index is then rebuilt.

A wrong key, a changed byte, a file cut short at any point, or a hostile file are all refused. A
wrong key is told apart from damage to the rest of the file, but not from damage to its first
64 KiB: both fail the first chunk, which is what a wrong key looks like.

A restore that is killed leaves a hidden `.hq-restore-...` folder next to the target (inside it,
for an existing empty folder), holding what it had unpacked, config included. A later restore
into the same target, or beside it, removes one a day old; into an existing folder it also says
when a younger one is why the folder is not empty. Delete a younger one by hand.

`hq backup verify FILE` does the same checks, the database check included, without restoring
anything (it uses a private work folder for the database alone, and removes it). Run it now and
then on a backup you have not opened: a backup nobody has opened is a hope, not a backup. A
restore or a verify refuses a backup that unpacks to more than 64 GiB unless you pass
`--max-size-gib`; the read-back that `create` does is sized from the backup it just wrote.

## The format, for anyone who needs to read it

Version 1. A 54-byte header in the clear (magic `HQBACKUP`, format, how the key was made, the
Argon2id cost and salt, a nonce base), then a gzip-compressed tar stream sealed with
ChaCha20-Poly1305 in 64 KiB chunks. Each chunk's nonce is the base with the chunk number mixed
in; its associated data is the whole header and a flag marking the last chunk. So a changed
header, a reordered, repeated or dropped chunk, and a file cut short at a chunk boundary all fail.
Passphrases go through Argon2id (64 MiB, 3 passes by default; a file may ask for at most 256 MiB,
10 passes and 4 lanes, so a hostile header cannot demand more of the machine). The code is in
`crates/hq-backup`.

## Limits

- It does not make a backup of a running machine's other state: the config unless asked, the
  environment, installed tools.
- A backup is not one instant. The database is snapshotted first and the notes are read over the
  seconds that follow, so a note saved during the backup can be newer than the database state.
  Notes changed afterwards are in the next one.
- A vault with over 5 million files and folders, or so many files that the list of them passes
  256 MB, cannot be backed up as one file; `create` says so instead of making a backup that a
  restore would refuse.
- The encryption library keeps its key in memory without wiping it when a backup ends. The key
  file and passphrase buffers this crate holds are wiped.
- Backups are not incremental: each is a whole copy, compressed. How much smaller it is depends
  on what the vault holds; text shrinks a lot, photos and PDFs hardly at all.
- A restore unpacks the whole vault into a work folder on the target's file system before it is
  put in place, so that file system needs about the vault's size free, and the backup file is
  read from wherever it is.
