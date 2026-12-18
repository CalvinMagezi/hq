# HQ's control of the owner's phone

HQ may be given more control of the owner's own phone, one rung at a time. This page is the contract every phone-control
feature keeps. The plan behind it is the vault note `Notebooks/Projects/HQ/Phone-Theme/Control-Expansion-Plan.md`.

## The model never sees the phone's screen, notifications or app use

That is the default and the only mode. Notification text and app usage are read on the phone, shown on the phone, and go nowhere
else: not to a model, not to HQ, not into the vault, not into a log. Using either with a model would need a new, explicit decision
from the owner; nothing here assumes it. App usage also falls under `docs/security/ADOPTION_DATA.md`. The control package's own
guard is `apps/android/app/src/test/kotlin/example/hq/spike/control/ControlBoundaryTest.kt`: it fails the build if that package
imports anything that reads the screen, notifications or usage, or opens a network connection. The listener and usage threads add
the same kind of test for their own packages.

## The ladder

Each rung is its own switch, off until the owner turns it on, in Settings under Permissions and privacy.

| Rung | What HQ may do | Switch |
|---|---|---|
| 0 | Open things and hand off, through links | none, always available |
| 1 | Modes, notices, small switches | Small switches |
| 2 | Home control through the HQ launcher | Home screen (shown once the launcher is installed) |
| 3 | Shell reach from the owner's Mac over adb | Mac shell |
| 4 | Operator mode (accessibility) | none yet: nothing is built on it |

Rungs 3 and 4 turn themselves off 15 minutes after they are turned on and when the screen goes off. Rungs 1 and 2 stay on until the owner turns them off or presses Stop.

## What every action goes through

`example.hq.spike.control.PhoneControl` is the one door.

- An action module declares its rung (`DeviceActionModule.rung`). The device-action handler asks `PhoneControl.begin` before it runs
  the module and closes the action with `end`, even when the module throws. A module with no rung (calendar, contacts, finance
  today) keeps its own permission checks and is not gated.
- While any action runs, an ongoing **HQ is acting** notice shows with a **Stop** button that works from the shade and the lock
  screen. If the owner has blocked this app's notices, no action starts: HQ does not drive the phone unseen.
- **Stop** ends every action and turns every rung off, as Stop everything takes back every grant. The owner turns back on what they want. The Stop everything button in Helpers calls it first, before it reaches
  the server, so it works with HQ out of reach.
- The launcher reads a `control` object in the HQ state: `rungs` (1 to 4, on or off), `acting`, `actingRung`, `expiresAt`,
  `stopRequested`. Switches and times only, never what HQ is doing.
- Every action is audited as one line of ids and codes: `time rungN action phase outcome`. An action id is a machine name
  (`^[a-z][a-z0-9_.]{0,47}$`); anything else is written as `unknown`. There is no field that can hold a sentence, and a test
  reads the class to keep it so. Lines queue on the phone and go to one vault note a month,
  `_system/phone-control/audit-YYYY-MM.md`, at most once a minute (at once after a Stop).

## Rules for a new phone action

1. Declare a rung; do not build a switch, a stop or a log of your own.
2. Name the action as a machine name, and act only after `begin` returns a token.
3. Keep every word a person reads in `apps/strings/en.yaml`.
4. A retry must not repeat the action: use the module's `RequestLedger`.
5. The deny list for banking, wallets, money, password managers, authenticators, system UI and the lock screen is
   `ScreenContextRules.DENIED_WORDS`. Reuse it; do not write a second one.
