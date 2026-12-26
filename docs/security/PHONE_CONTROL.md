# HQ's control of the owner's phone

HQ may be given more control of the owner's own phone, one rung at a time. This page is the contract every phone-control
feature keeps. The plan behind it is the vault note `Notebooks/Projects/HQ/Phone-Theme/Control-Expansion-Plan.md`.

## The model never sees the phone's screen, notifications or app use

That is the rule for everything the HQ app does, with one exception the owner asked for on 2026-12-24: seeing and
controlling screens ("both I or hq can control the screens", desktops and phones). HQ's chat may look at a phone's screen
through a computer's `adb` or through the HQ app's screen service (rung 4, below), after a yes for that phone, and never
while a money, password, authenticator or key app, or HQ's own app, is in front. A picture can hold a notification banner;
it goes to the model like the rest of the picture.

Otherwise it holds: notification text and app usage are read on the phone, shown on the phone, and go nowhere
else: not to a model, not to HQ, not into the vault, not into a log. Using either with a model would need a new, explicit decision
from the owner; nothing here assumes it. App usage also falls under `docs/security/ADOPTION_DATA.md`. The control package's own
guard is `apps/android/app/src/test/kotlin/example/hq/spike/control/ControlBoundaryTest.kt`: it fails the build if that package
imports anything that reads the screen, notifications or usage, or opens a network connection. The listener and usage threads add
the same kind of test for their own packages (`NotifsBoundaryTest` for the listener).

## Notifications on the phone (rung 1)

The phone's own notifications are read by `example.hq.spike.notifs.HqNotificationListener`, only to show them to the owner on this
phone: dots and a panel on the HQ home screen, and a reply in place. The guard is
`apps/android/app/src/test/kotlin/example/hq/spike/notifs/NotifsBoundaryTest.kt`. It fails the build if the package can reach the
network, HQ, the launcher's state, a log or a file, or if anything that talks to HQ or a model imports it.

- **Held only while Small switches is on**, and only after the owner allows notification access in Android. Turning the switch off,
  the grant going away or the service stopping empties it.
- **Memory only.** Nothing is written to disk, a log, the vault or the HQ state. The shade is the source of truth: the listener
  refills from it when it connects and when the phone unlocks. The only stored thing is the owner's mute list, package names only.
- **The deny list runs first**, on the package name alone, before any word of the notification is read: `ScreenContextRules.denied`
  (banks, wallets, money, password managers, authenticators, system UI, the lock screen, HQ itself). Muted apps, ongoing notices,
  group summaries and notifications the app marked secret are not held either.
- **While the phone is locked** every title and text is dropped and only per-app counts remain. Words return on unlock.
- **Held at most six hours and 200 rows**, oldest dropped first.
- **The door for the launcher** is `content://<appId>.notifs`, protected by the same signature permission as the HQ state:
  `status`, `counts` (per app, locked or not) and `rows` (words, only while unlocked), plus `call("reply" | "mute" | "unmute")`.
  A call checks the caller's permission itself.
- **Reply in place** goes through the notification's own reply box and through `PhoneControl` like any action (`notif.reply`:
  the rung, the HQ is acting notice with Stop, the audit of ids and codes). A repeated request id never sends twice. The text the
  owner types is never logged or audited. A model never starts a reply: the owner types it on the phone.
- There is no summary, no search by a model and no "ask HQ about this notification". Using a notification with a model would need
  a new, explicit decision from the owner.

### Watches read notifications and text messages, on the phone only

A watch the owner asked for ("tell me when a text from my power company mentions a token") is matched by
`example.hq.spike.watches.MessageWatch` ([WATCHERS.md](../WATCHERS.md)). It is the one other reader of notifications, and the
decision above still holds for it: no word goes to HQ or a model.

- It runs only for a message watch the owner turned on with a tap on this phone, whatever Small switches is set to. HQ saying a
  watch is on is not enough.
- The listener hands it a notification only when the watch names that app, after the deny list, the mute list and the secret and
  ongoing rules. Banking and money apps are never read, so money watches use the text message.
- Matched words are shown in a local notification (hidden on the lock screen) and kept nowhere. HQ is told the watch's id.
- `WatchesBoundaryTest` fails the build if a file that sees the words can reach HQ or the network, or if the file that talks to HQ
  reads words.

## The ladder

Each rung is its own switch, off until the owner turns it on, in Settings under Permissions and privacy.

| Rung | What HQ may do | Switch |
|---|---|---|
| 0 | Open things and hand off, through links | none, always available |
| 1 | Modes, notices, small switches | Small switches |
| 2 | Home control through the HQ launcher | Home screen (shown once the launcher is installed) |
| 3 | Shell reach from the owner's Mac over adb | Mac shell |
| 4 | See and use the screen (accessibility), for the owner and, after a yes, HQ's chat | Screen control |

Rung 3 turns itself off 15 minutes after it is turned on and when the screen goes off. Rung 4 is for using the phone while
away from it, so it stays on with the screen dark and turns itself off 12 hours after it is turned on (the owner's choice,
2026-12-25). Rungs 1 and 2 stay on until the owner turns them off. Stop ends them all.

## Screen control (rung 4)

`example.hq.spike.screen.HqScreenService` is an accessibility service. It needs two yeses from the owner: Android's own
accessibility setting and the Screen control switch. Android 11 or newer.

- **It acts only when asked.** It subscribes to no events. It connects to HQ on this phone over a socket inside the app's own
  folder (`hq_tools::phone_app`), only while the switch is on, and answers one request at a time.
- **HQ is kept out** of money, password, authenticator and key apps and HQ's own app, and of a locked phone, by the service
  itself (`ScreenRules.allow`, the same words as `ScreenContextRules.DENIED_WORDS`, less the parts of Android a screen passes
  through). Back, Home, Recent apps and Wake always work, so it can leave. The owner's own requests from the Screens page are
  kept out of nothing.
- **HQ can read the screen as names** (buttons, links, fields, words) and press or fill one by name. It is a look: the same
  guard, notice and audit line, and no password field's text is read.
- **The person holding the phone comes first.** While HQ has been working, one invisible pixel (`HandsOn`,
  `FLAG_WATCH_OUTSIDE_TOUCH`) is told that a touch happened somewhere else. It is told nothing about where or on what. A touch
  that is not one of HQ's own gestures refuses HQ's taps and typing for a minute after the last one, and ends its yes.
- **Every touch, key and typed word, and every look by HQ, goes through `PhoneControl`**: the HQ is acting notice with its
  Stop, and one audit line of ids and codes. The owner's own looks are not listed one by one.
- **Nothing is kept or sent elsewhere.** No picture or word is written to a file or a log, and the package opens no network
  connection (`ScreenBoundaryTest`).

## What every action goes through

`example.hq.spike.control.PhoneControl` is the one door.

- An action module declares its rung (`DeviceActionModule.rung`). The device-action handler asks `PhoneControl.begin` before it runs
  the module and closes the action with `end`, even when the module throws. A module with no rung (calendar, contacts, finance
  today) keeps its own permission checks and is not gated.
- While any action runs, an ongoing **HQ is acting** notice shows with a **Stop** button that works from the shade and the lock
  screen. If the owner has blocked this app's notices, no action starts: HQ does not drive the phone unseen.
- While HQ looks at or uses the screen, the screen service also floats a **Stop HQ** button over the app in front. It is the
  narrow one: the phone refuses HQ's looks and touches for a minute and HQ's yes for this screen ends. No rung goes off.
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

## Modes (rung 1)

A mode is a named state that sets a few things at once: Do Not Disturb, the ringer and the media volume
(`apps/android/app/src/main/kotlin/example/hq/spike/modes/`). The table of what each mode asks for is `ModeEffects`; a mode leaves
alone whatever it does not name.

- **Off until two things are true:** the owner's Small switches switch (rung 1) is on, and the owner has given Do Not Disturb access
  in Android's own settings. Without the second, a mode does not start and nothing is written.
- **Started by:** the owner's pick in Settings; a calendar event that is on now (any visible calendar; all-day events and events
  longer than 8 hours are ignored); or the owner's night hours. Calendar and night starts are separate switches, both off by default.
  A pick stays until the owner changes it; a started-by-itself mode ends with its window.
- **Every start goes through `PhoneControl`** (action `mode.set`): the HQ is acting notice with its Stop, and one audit line. The
  calendar read keeps only an id and two times; there is no field for a title, place or person.
- **Ending never needs the door.** Pressing Stop, turning the switch off, or the window ending puts back what the owner had, even if
  notices are blocked, so a refusal can never leave the phone in Do Not Disturb. Stop also keeps the window that is on from
  starting the mode again until it is over. Only the fields a mode changed are written back.
- The launcher reads the mode name in `control.mode` of the HQ state (`normal`, `meeting`, `focus`, `night`, `driving`). It never
  edits modes; it only draws them.

## Screen time (rung 1)

The owner's own app use, read on the phone with Android's Usage access
(`apps/android/app/src/main/kotlin/example/hq/spike/usage/`). It is shown in Settings and, as package ids with milliseconds, to the
HQ launcher through a signature-protected provider (`<appId>.usage`) for its suggestions.

- **Never sent anywhere and never given to a model.** The usage package may not import HQ's client, the network, a log, a file
  or the HQ state; `UsageBoundaryTest` fails the build if it does. It is also adoption data under `ADOPTION_DATA.md`: it stays on
  the device.
- **Nothing is kept.** Android holds the history. Each look asks Android again; the only thing the app stores is how far back the
  owner's look goes (today or 7 days).
- **The deny list wins.** Banking, wallet, money, password manager, authenticator and system apps are never listed, and their
  time is left out of the total (`ScreenContextRules.denied`). The launcher's own time and this app's are left out too.
- It needs the Small switches switch and the owner's Usage access, and shows nothing without both.

