# A phone as a site server: what works, what does not, how to test it

The question: can one spare Android phone serve a small site on its local network with no internet,
and lose nothing through restarts, a locked screen, a pulled charger and a full disk? This records a
first pass on a Linux build of the phone's feature set, a first pass on a real phone, and the steps
for the run. Restart, power cut, full storage and an unplugged lock have not been tried on a phone.

## Measured on a phone

A Galaxy Note 10+ (SM-N975U, Android 12, security patch 2023-08-01), on USB power, reached over
`adb`, with a test copy of the app beside the installed one. 1,000 made-up records.

| Check | Result |
|---|---|
| Save, p50 / p95 / max | 49 ms / 77 ms / 133 ms. Read p50 39 ms |
| Test app memory | about 180 MB, near-empty vault. Not exempt from battery optimisation |
| Same record sent again | the original is returned (20 of 20) |
| Same id with different content | the original is returned with no error (20 of 20): **the new content is dropped** |
| Force stop and reopen | answering again in 2.4 s, 1,000 of 1,000 intact |
| Screen locked, about 20 minutes | locked and answering at all 20 one-minute checks, 100 new saves kept |
| Backup from Settings | worked with no account. Not restored yet |
| First start | no account needed. An obviously fake model key was accepted without a check, and Settings then said "Connected" |

The phone stayed online and a computer was needed to install and sign in, so a first start without
internet is not proven. A first lock run was discarded: the phone unlocked itself after 9 s, cause
unknown.

## Measured on Linux

`hq` built as the Android build is (`release-small`, features `telegram,suite,tunnel,bridge,speak`),
run with `profile: mobile` on an x86 server, in a network namespace that had a loopback interface and
nothing else. 1,000 made-up records, one note each, with `scripts/site-bench.py`.

| Check | Result |
|---|---|
| Start to answering `/health`, empty vault | 0.6 s |
| Memory in use, idle then after 1,000 saves | 100 MB, 115 MB (a phone with a real vault has measured over 400 MB) |
| Save, p50 / p95 | 1.6 ms / 5 ms, before saves were flushed to disk. A phone's storage will be much slower |
| `kill -9` after the saves, and again during a run | every acknowledged record read back |
| Disk full | each save refused with "No space left on device", none acknowledged, all earlier records intact |
| Same record sent again | the original is returned, no second note |
| Same id with different content | **also reported as saved; the new content is dropped without a word** |
| Second device after the serving side restarts, no relay | **failed** (fixed, below) |

A process kill does not test a power cut: the operating system still holds what was written. That
needs a forced restart of a real phone, step 7 below.

Two faults the run found are fixed with this document:

- The bridge took a new UDP port at every start. With no relay, a paired device could not find it
  again: a ping timed out after 60 s. With a kept port it answered at once.
- A note made over the web API was not flushed to storage before HQ said it was saved, and a save
  that met a full disk left an empty note behind.

## What the phone app does not do today

Read from the code. Only the fake model key was tried on a phone.

- **Nothing on the local network can open its web app.** The app always binds the web server to
  `127.0.0.1`. Another device gets in only through the bridge: a second phone running the HQ app, or
  a computer running `hq`. A tablet with only a browser cannot.
- **Whoever gets in is the owner.** A followed phone receives the full web sign-in. There is no
  operator role that may enter records and nothing else.
- **First start asks for a model key.** A site with no account has to restore a backup that carries
  one, or be given one (`hq provision give`).
- **After a reboot it waits for the first unlock.** Android sends the boot signal only then.
- **An older release does not install over a newer one.** Going back means uninstall, install the
  old release, and restore a backup made by that old release: a restore refuses a database from a
  newer HQ. So take a backup before every update and keep it with the old APK.

## What a dairy app's offline entry can rely on

The register belongs inside the existing dairy app, with no second screen for entering data. That app
was not read or run for this work, so what follows is only about the phone running HQ.

- **It cannot count on HQ to serve it.** HQ's app listens on `127.0.0.1` only, so a second device
  cannot open a page from the phone in a browser over Wi-Fi.
- **It cannot count on HQ for an operator sign-in.** There is none: a paired device is the owner.
- **It should keep its own records.** HQ's note API is not a register: it keeps a resend id for 7
  days and treats a changed resend as a repeat.
- **HQ can take approved summaries** from it, as notes. The dairy app should not need HQ to accept an
  entry.

Whether the phone can host the dairy app itself was not tested.

## The parked pack crate (`hq-pack`)

Put back in the workspace in a scratch copy: it builds and its 72 tests pass, and its stock colours
still match `apps/tokens/tokens.yaml`. **Leave it parked.** A pack changes colours, wording, which
tools and built-in skills stay on, four defaults and the first-run order. Nothing loads one. A site
kit needs a network door, roles, a data template and offline help, and a pack gives none of them.
`docs/plans/deployment-packs.md` also names code that has since moved (`config_manage`, the colour
constants in `HqTheme.kt`).

## Three devices, and what survives

| Profile | Reaches the phone by | Without the internet | If the phone is gone |
|---|---|---|---|
| Phone that serves | its own app | notes and tasks work; chat needs a model | nothing of the site, unless a copy was taken |
| Laptop for heavy work | paired `hq` on the same network | works while both keep their addresses | keeps its own tools; has the site's data only if it keeps a standby copy or a backup |
| Tablet that captures | the HQ app, showing the phone's HQ | same | shows the last copy it holds; sends wait on the tablet |

The rows about the laptop and the tablet have not been tried with the internet off.

## The run on a phone

Needs: a spare phone, a computer with `adb` and Python, a second device with the HQ app, a Wi-Fi
router with its internet cable out. Use a phone or a test copy of the app whose data may be thrown
away. A test copy beside the installed app is built with `-Phq.appId=online.agenthq.app.site
-Phq.port=5699` (`apps/android/README.md`); then pass that id as `--app`.

1. Record the phone: `scripts/site-bench.py facts`, plus charger, screen lock and the battery
   settings ([KEEP_RUNNING.md](../KEEP_RUNNING.md)).
2. Install, finish first start, and note every step that needed the internet, an account or a
   computer.
3. Reach it from the computer: `adb forward tcp:47480 tcp:5678` (`tcp:5699` for the test copy). If the
   computer runs its own `hq bridge`, 47480 is taken: forward another port and pass it as `--url`. Make a sign-in code in Settings,
   Devices, run `scripts/phone-hq.sh signin <code>`, and use
   `--token-file ~/.hq/phone-report-token` below.
4. Pull the router's internet cable. Pair the second device, direct only (Relay row: `none`).
5. `write --ledger run.jsonl`, then `verify` and `replay`. Keep the three reports.
6. One at a time, each followed by `verify` and a look from the second device, writing down every
   time you had to touch the phone:
   lock the screen for an hour on the charger; the same unplugged, noting battery percent before and
   after; force stop and reopen the app; restart the phone and leave it locked for 10 minutes, then
   unlock.
7. Power cut: start `write --ledger cut.jsonl` and force the phone to restart in the middle (hold
   power and volume down). After it is back, `verify --ledger cut.jsonl`.
8. Fill storage to under 100 MB free with a large file over `adb`, write, delete the file, verify.
9. Back up from Settings, restore onto a clean install (the second device or the test copy), and
   `verify` against that.

Pass: nothing acknowledged is missing after any step, a save stays under 2 s, and every manual touch
is written down. A step where Android stopped HQ means the honest promise is "on the charger, and
look at it daily", not unattended service.
