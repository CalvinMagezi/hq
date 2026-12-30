---
audience: owner
order: 33
summary: "See and control a computer's or an Android phone's screen, yourself or through HQ."
updated: 2026-12-28
---

# Controlling screens

You can see the screen of any computer HQ is connected to, and click and type on it, from the
phone app or the web. HQ can do the same in chat. Nothing else is installed: the computer's own HQ
host does the work and the pictures travel over the link you already have to it. There is no relay
and no third-party remote desktop.

## Set up a computer, once

**macOS.** Run `hq host install` once if you have not. It gives `hq` a signing identity that stays
the same across updates, so macOS keeps the permissions. Then, in System Settings, Privacy and
Security, turn on `hq` under **Screen Recording** and under **Accessibility**, then run
`hq host reload`, which keeps its terminals running. The Screen page says which of the two is missing.

If `hq` is on in that list and the Screen page still says it is missing after a reload, the entry
was probably made for an `hq` signed with an older certificate. macOS keeps showing it as on but
refuses the new one. Select each `hq` entry and remove it with **−**, add the `hq` that the host
runs (often `~/bin/hq`) with **+**, and run `hq host reload` again. `hq doctor` on that Mac reads macOS's privacy log
and says so when this is what happened, if your user may read that log.

**Linux.** The host needs an X11 session and must know where it is. If it runs as a user service
and the Screen page says there is no screen, run
`systemctl --user import-environment DISPLAY XAUTHORITY` from a terminal inside the desktop, then
restart the service. Wayland is not supported yet.

Install `tesseract-ocr` there too (`sudo apt install tesseract-ocr`). With it HQ can read the words on the screen, wait
for them and press them by name.

**Windows, with HQ in WSL2.** HQ inside WSL2 cannot see the Windows desktop, so a small program,
`hq-screen.exe`, does the looking and clicking on the Windows side. It needs no administrator
rights. In PowerShell:

```powershell
& ([scriptblock]::Create((irm https://agent-hq.online/install.ps1))) -Screen
```

Add `-Distro <name>` if HQ is not in your default WSL distribution. The program copies itself to
`%LOCALAPPDATA%\hq-screen`, starts now and again at each sign-in, and talks only to the HQ on the
same PC: both sides must prove they hold a key that stays inside WSL. The install ends by having HQ
look at the screen once; `hq host windows-screen test` in WSL repeats that check.
`hq host windows-screen` there shows these steps, and `hq host windows-screen off` turns it off.

If it does not answer and another antivirus than Windows' own is installed, add
`%LOCALAPPDATA%\hq-screen\hq-screen.exe` to its exceptions: the program is not code-signed yet.

What is different on Windows:

- A locked PC, the sign-in screen and a UAC prompt cannot be seen or clicked, and HQ cannot unlock it.
- A window run as administrator can be seen, but not clicked or typed into.
- It works while you are signed in, and needs a PC with WSL2. HQ Lite alone cannot do this.
- `hq-screen.exe` does not update itself. Run the line above again after a release that changes it.

A computer needs a release with screen control before it shows up as able to do it.

## Set up an Android phone, once

A phone is reached through a computer that HQ is already connected to. That computer can be the phone itself (below).
Nothing is installed on the phone. iPhones cannot be controlled this way.

### With no cable (Android 11 or newer)

The computer needs `adb` 30 or newer, and it and the phone must be on the same Wi-Fi or private network.

1. On the phone, open Developer options and turn on **USB debugging**, **Wireless debugging** and
   **Disable adb authorization timeout**.
2. In HQ, open the Screen page and choose **Add a phone** (on a phone it is under the three dots).
3. Type the **IP address & port** from the phone's Wireless debugging screen.
4. On the phone tap **Pair device with pairing code**, and type the port and the six digits it shows.

The phone then shows as "<model> on <computer>". A phone that computer has paired with before needs only the address.
Both the port and Wireless debugging change when the phone restarts, so add it again by its new address. Only you can
add a phone: HQ and other agents cannot. They ask to use it with the same approval card as for a computer.

### With a cable

1. On the computer, install `adb` (`brew install android-platform-tools` on a Mac).
2. On the phone, turn on Developer options, then USB debugging.
3. Plug it in, unlock it, and tap **Allow** on "Allow USB debugging" with "Always allow" ticked.

On a phone, tap taps, hold is a long press, and there are keys for Back, Home, Recent apps and Wake. HQ can also
turn the screen off (`lock`).
Typing takes plain English characters only. A banking app and some lock screens picture black.

## A phone that runs its own host

An Android phone that runs an HQ host of its own (in Termux, see [AGENT_HOST.md](AGENT_HOST.md)) can be driven by that
host, so no computer has to stay on beside it. This is the phone that stays at home while you are away. HQ can stay on
another phone.

Read this first. `adb` can do almost anything on the phone, and it goes to everything that runs in that phone's Linux, not
only HQ: coding helpers there run without a sandbox, so they can see and use the whole phone, money apps included, with no
card. Take money apps off such a phone, or do not do this.

Once, with no cable:

1. In the phone's Linux, install `adb` (Ubuntu 24.04 or newer: `apt install adb`).
2. Do the four steps of **With no cable** above, picking this phone's own host under **Add a phone**.

HQ sees the address is the host's own, so it also moves `adb` to port 5555, which stays until the phone restarts, with
or without Wireless debugging. It then shows on the Screen page as "<model> on <that host>", once: `adb`'s own second
name for it (`emulator-5554`) is left out.

With a cable instead: `mkdir -p ~/.hq/phone && echo 5555 > ~/.hq/phone/self` in the phone's Linux, then
`adb tcpip 5555` on a computer the phone is plugged into, and tap **Allow** on the phone.

While `adb` listens on a port, anyone on the same network can knock on it. The phone lets in only computers you allowed,
so never tap Allow on a question you did not expect.

- **A restart of the phone ends it.** Unlock the phone, make sure its host is running, turn Wireless debugging on and
  press **Restore phone** on the Screen page. The host finds the new port on the phone itself, so there is nothing to
  type and no new code. Only you can press it.
- **Screen lock.** A lock screen that only needs a swipe needs no setup: **Unlock** is on the Screen page, and HQ can
  open it by itself with no card. For a lock screen with a PIN, on the phone's Linux run `hq host phone-pin` and type it
  (digits only). Ask HQ to unlock it, or let it: no card is shown, storing the PIN is your yes. The PIN is typed only
  while the phone says it is locked, twice at most if it is wrong, and is never sent to HQ or shown to the model. It is a
  file only that Linux user can read, so anything else running as that user can read it too. Outside agents and helpers
  cannot ask HQ to unlock. `hq host phone-pin forget` removes it. **Stop everything** does not.
- **Lock.** A phone that has **Unlock** has **Lock** beside it. It turns the screen off, and the page stops
  looking, since looking wakes the screen. The phone locks as its own settings say: keep "power button instantly locks"
  on (Android's usual setting). A second Screens page left open on the same phone would wake it again.
- **Android 12 and newer stop extra background programs**, which ends helpers part way. From that Linux, once:
  `adb -s 127.0.0.1:5555 shell device_config set_sync_disabled_for_tests persistent` and
  `adb -s 127.0.0.1:5555 shell device_config put activity_manager max_phantom_processes 2147483647`
  (the first stops the value being overwritten, and also stops Google's other remote settings changes;
  `... set_sync_disabled_for_tests none` puts them back). On 12L and newer use
  `adb -s 127.0.0.1:5555 shell settings put global settings_enable_monitor_phantom_procs false` instead.
- **It cannot start a phone that is switched off.** A phone whose battery ran out stays off until someone presses the
  power button.
- **Fewer cards.** You can [open that host to HQ](security/OPEN_COMPUTERS.md), so work on it from your chat stops
  asking. Read what that reaches first.
- Not yet tried on a real phone.

## Apps HQ stays out of

HQ does not look at or touch an app whose package name has a word for money, passwords or sign-in codes in it, or is one
of the banks, mobile money and money apps listed by name. No list covers them all. On a phone, open an app and choose
**Keep HQ out of this app** (under the three dots on a phone) to add it. The list is `~/.hq/phone/keep_out` on the
computer that reaches the phone, one package a line; only a person at that computer can take one off. It does not stop
you, using the Screen page yourself, and it does not stop coding helpers that run `adb` on that computer. It does not
apply to the phone HQ runs on through the HQ app.

## The phone HQ runs on, with no computer

When HQ runs on an Android phone (Android 11 or newer), the HQ app can show and use that phone's own screen. Once:

1. In AgentHQ, open **Permissions and privacy** and turn on **Screen control**.
2. Tap **Accessibility settings** under it and turn on **AgentHQ screen control**. If Android says the setting is restricted
   (13 and newer), open AgentHQ's app settings, choose **Allow restricted settings** from the menu at the top, and try again.

It then shows on the Screen page and to HQ's chat as **This phone**. It stays on for 12 hours, also with the screen off, then
turns itself off; turn it on again before you leave. Typing takes any language on Android 13 and newer. It cannot unlock a
locked phone.

While HQ is looking at or using the phone, a red **Stop HQ** button floats at the top of whatever app is in front. Pressing
it ends HQ's control of the screen at once, looking included, keeps it off for a minute, and HQ asks again before coming
back. Screen control stays on. HQ's pictures leave the button out and HQ's taps go through it. Stop on the "HQ is acting"
notice is the bigger one: it turns screen control off.

## From your phone or the web

In the phone app open **Settings, Computer screens**; on the web open `/screen`. Then pick a computer or phone.

| Do this | To |
|---|---|
| Tap | click |
| Tap twice | double click |
| Hold | right click |
| Hold, then move | drag |
| Swipe | scroll |
| Pinch with two fingers | zoom your view (nothing is sent) |

**On a phone or tablet** the picture takes the whole height and the controls sit under it:

- **Keyboard** opens a typing box above your phone's keyboard, and closes in on the spot you last tapped so you can
  read what you type. The send arrow types; Enter types and presses Enter.
- **Cmd, Option, Ctrl and Shift** (Ctrl, Alt, Shift and Super off a Mac) stay held for the next click or key. Tap Cmd,
  then type `l`, to send Command L.
- **Unlock** shows for a computer or phone that has its password or PIN stored (see Unlocking below).
- **Fill** zooms the picture to the full height in one tap, and **Fit** takes it back. **Display** moves to the next
  screen of a computer with more than one.
- The **three dots** hold copied text, Keep HQ out of this app, Use less data and Check again.
- While HQ is using the screen, a bar above the picture says what it is doing and has **Stop**.

**With a mouse and keyboard**, type in the box and press **Type** or **Type and Enter**. The keys row has Enter, Tab,
Escape, Backspace, copy, paste and the arrows.

## From a computer

In the Mac app, **Screens** is a row in the sidebar (Option Cmd 4). In a browser, search for **Go to Screens** (Cmd or
Ctrl K), or open **Settings, Devices, Computer screens**.

The whole screen of the other computer fits in your window. Click the picture, and your mouse and keyboard go to it until
you click outside.

| Do this | To |
|---|---|
| Click, double click, right click | the same there, with Cmd, Ctrl, Option or Shift held if you hold them |
| Rest the pointer | move its pointer, so hover menus open |
| Drag | drag (it moves when you let go) |
| Scroll with the wheel or two fingers | scroll, sideways too |
| Pinch the trackpad | zoom your view (nothing is sent); **Fit** goes back |
| Type | type there. From a Mac to a Linux or Windows computer, Cmd is sent as Ctrl |
| Cmd V | paste what was copied on that computer |
| Cmd Shift V, or **Type my clipboard** | type what you copied on this one (up to 4,000 characters) |

Your browser and your own system keep some keys, such as Cmd Tab and Cmd W, so there are buttons for them: **Switch app**,
**Spotlight**, **Close window**, **Quit app** for a Mac.

## The live view, and data

The picture follows the screen by itself and stops while the page is hidden. The computer holds each
request until something changes (up to five seconds), then sends only the squares that did, so a still
screen costs close to nothing and a line of typing costs a few kilobytes. It is not video: a screen
where everything moves, such as a film, shows as a few pictures a second, held to about 400 KB a second.

**Use less data** asks for a smaller, rougher picture and fewer of them (about 60 KB a second at most).
It starts on when your browser says you are saving data, and is remembered. The line beside it counts
the picture data received since you opened that screen. Zooming asks for a sharper picture.

Measured on a test Linux computer with a 1280 by 800 screen, browser and computer on one machine: a
full picture of a page of text was 180 KB (95 KB saving data), a typed line 4 to 7 KB, a still screen
three or four tiny requests in twenty seconds, and a press showed on the page in about a quarter of a
second. Your link adds its own delay. Nothing has been measured on a Mac or a phone, where taking the
picture is slower.

## Copied text

**Get copied text** on the Screen page shows what was last copied on a computer (Mac or Linux), with a button to copy it
to the device you are holding. Use it for a code or a link you need on your phone. The other direction needs nothing: paste
into the type box. It is yours alone: HQ's chat has no way to read it, and it is refused while HQ is using a screen. Passwords
you copied are copied text too.

## Unlocking a Mac

A locked Mac can be opened from the Screen page with **Unlock**, once you have stored its password on it. On the Mac itself,
in Terminal:

    hq host screen-password

It asks for the password twice without showing it. `hq host screen-password forget` removes it.

What this means:

- The password is kept in that Mac's Keychain. It is not sent to HQ, your phone or anyone, and no command prints it. Another
  program asking the Keychain for it gets a prompt on the Mac.
- It is typed only while macOS says the screen is locked, and only when you tap Unlock. HQ's chat cannot do it.
- **Anyone who can open your Screen page can unlock the Mac.** Protect HQ's web link and your phone accordingly.
- A sleeping Mac cannot be reached. While a password is stored and the Mac is plugged in, HQ keeps it from sleeping by
  itself; the screen still turns off and locks. On battery, or with the lid closed, it sleeps as usual.
- After a restart, someone has to log in at the Mac once first.
- After two tries that do not open it, HQ stops until you store the password again, so the account is not locked by retries.
- Tried on one Mac so far, with macOS 27.2: it was locked, and Unlock on the phone opened it. Try it on yours before you
  rely on it. If macOS refuses typing on its lock screen, Unlock says it did not work.

## Locked, on battery, about to sleep

The Screen page and HQ's list of computers say when a computer is locked (Mac only), when it runs on its battery, and when
it is about to sleep. HQ reads this before anything is asked of you, so you know what you are saying yes to. A line that is
missing means the computer could not tell, not that all is well. "About to sleep" is worked out from the Mac's sleep
settings and how long it has sat idle, and is not shown while something is holding it awake.

Each unlock made from afar is recorded on the computer that was unlocked, with the time and the device that asked, and the
Screen page lists the latest ones. An unlock that is not listed was someone at the keyboard. The record is in
`~/.hq/screen-unlocks.json` there and keeps the last 50.

## One app only

HQ, or an agent, can ask for one app on a computer instead of the whole screen, such as just the browser. The approval
card then names the app, and the yes opens that app and nothing else for its thirty minutes.

- The picture is the app's front window, with its open menus and dialogs. Other apps, the desktop, the Dock or taskbar
  and notifications are left out or black.
- Reading by name lists only what that app shows.
- A click has to land on the app and typing has to go to it. Shortcuts that switch app or open a launcher are refused.
  HQ brings the app to the front when it has to. On a Mac it also opens the app if it has no window.
- It hides other apps, not the app's own contents: a browser still shows its tab titles.
- On a Mac the menu bar is outside it, so HQ uses keyboard shortcuts there.
- Phones have no such limit yet.
- While an agent holds only one app, a call that does not name the app is refused. HQ's own chat can still give the
  app up and then look at the whole screen, which it may do without a card, as before.

Tried on Linux. Not yet on a real Mac or Windows PC. A computer needs a release with this before it can do it; an older
one refuses and shows nothing.

## By name

On a Mac, on an Android phone and on the phone HQ runs on, HQ can read what is on the screen as names (buttons, links, fields
and words) and press or fill one by its name, such as **Authorize**. This needs no picture, so it is quicker and sends less to
the model. A name has to match as a whole, though not its case or its quote marks. A heading and a button that say the same
mean the button; when two buttons share a name, HQ has to say which. A step by name waits up to a few seconds for something
that is not there yet or is still greyed out. A read also says which app it came from, and when the front window is on
another display.

Some apps draw their own screen and name nothing; HQ then uses the picture and positions. Chrome builds its list of a page
only when asked, so HQ reads an empty page once more. On a Mac, macOS sometimes will not say which app is in front; HQ
then asks the app that owns the front window.

A Linux computer cannot say what is a button or a field. With `tesseract-ocr` installed, HQ instead reads the lines of
text off the picture, on that computer, and can wait for one or click one. It cannot fill a field by name there, and it
may miss or misread a word, small or faint print most of all. It then looks at the picture and uses positions. Without
`tesseract-ocr`, Linux computers have pictures and positions only.

## Waiting

HQ can put waits between its steps, so a whole flow, such as a sign-in that loads a second page, is one call and not one
look after each step. It can wait until some words show on the screen or go away (where it can read by name), until the
screen stops changing (any computer), or for a few seconds. If what it waits for does not happen in time, the steps after
it do not run, and HQ gets a picture of where things stand. One wait is 15 seconds unless HQ says otherwise, and the
waits of one call add up to 90 seconds at most. **Stop**, **Stop everything** and taking over end a wait at once. Moving
the mouse on the computer is noticed when HQ next clicks or types.

A click by position is chosen from a picture, and a page can move before the click lands. Before the first step of a call
that points at a place, HQ looks again, and if that spot has changed it clicks nothing and chooses again from the new
picture. An unchanged screen sends no picture for this check.

## Password apps on a computer

On a Mac, on Windows and on a Linux computer with X11, the windows of password managers and authenticator apps (1Password,
Bitwarden, KeePassXC, Keychain Access, Passwords, Proton Pass, Dashlane, LastPass, Authy and the like) are blacked out in
every picture HQ or an agent takes. HQ cannot click into them, and while one is in front it cannot type or read the screen
by name. It can still switch away from it or close its popup with Escape. Your own Screen page shows them. This covers
the app's windows, not a browser extension's popup or a password page inside a browser.

## Taking over

Your input comes before HQ's.

- **On a computer**, move the mouse or the trackpad. HQ sees the pointer is not where it left it and stops.
- **On the phone HQ runs on**, touch the screen.
- **From the Screen page**, click on the screen HQ is using. That click is refused, HQ is stopped, and you can click again a
  few seconds later.

HQ stays off for a minute after your last move, and its yes for that screen ends, so it asks again. It notices this only if
it worked on that screen in the last five minutes. Typing on a computer without touching the mouse or trackpad is not noticed,
and a phone plugged into a computer does not notice your touch. **Stop everything** works in every case.

## HQ doing it

Ask in chat, for example "open the sign-in page on the laptop and click Authorize". HQ uses the
`computer_screen` tool. The first time it wants to click or type on a computer you get one card,
good for 30 minutes on that computer. **Stop everything** ends it at once. HQ looking at a screen
needs no card, and the picture goes to the model you are chatting with, like any other picture HQ
looks at.

Before a card, HQ asks the computer whether it could use your yes. A missing permission, both named at once, or a locked
screen (on a computer whose build reports it) is said to you in chat, and no card is raised.

Inside those 30 minutes HQ clicks and types as much as the task needs, with no card for each step, also when the chat has
read a web page or a mail before. Such text could steer what HQ does there, so the card says so when it applies; watching
the screen, moving the mouse or **Stop everything** are how you end it.

A step that pays, sends or deletes is marked by HQ and asks again, even inside those 30 minutes. Pressing a button by a
name that says so (Send, Pay, Buy, Delete and the like) counts as such a step whether or not HQ marked it.
A plain click at a point is looked at first: HQ reads what is under it, and if that is a button with such a name the
click is held until HQ marks it, which asks you. This costs one reading of the screen for each such click.

What this does not catch: a computer that cannot name what is on screen (Linux without the text reader, a remote
desktop or drawing inside a window), a button with a picture and no name, Return pressed in a message box, and a
drag onto a bin.

While HQ is clicking or typing, and for five seconds after, HQ's server takes nothing that only you
may do: an Approve or an answer, letting an app or device in, letting HQ ask or do more, spending,
keys and the app lock, deleting for good, or a click through the Screen page. Those are turned down
with "press again". This stops HQ answering its own card through a window on that computer. It does
not stop HQ typing into its own chat or writing a note on screen, so do not leave HQ's app open on a computer you let it drive for work you
would not trust it with.

With **Skip permissions** on there is no card. See
[security/SKIP_PERMISSIONS.md](security/SKIP_PERMISSIONS.md#screens) for what still waits.

A yes covers one computer, or one phone: saying yes to a computer does not open the phone plugged
into it.

On a phone HQ is also kept out of money, password and authenticator apps, and HQ's own app and key
store. It can still press Home to leave one. You are not kept out of anything from the Screen page.
HQ cannot unlock a locked phone.

## Watching it work

While HQ, or an agent you said yes to, is using a screen, a card shows up by itself in the web app and on Android. It says
who is using which screen, shows the live picture with a ring where the last click landed, and says the step in plain
words. It never shows what was typed. The card goes away after 90 seconds with no step.

- **Stop** ends every control of that computer, phones plugged into it included, and keeps HQ and the agents off it for a
  minute. The next step is refused. A step already sent to the screen is not called back.
- **Take over** does the same and opens the Screen page on that screen, so you carry on yourself.
- **Hide the screen** keeps the card without the picture, which saves data. The picture is the data saver one.

On the Screen page the card has no picture, since the screen is already there. The Android app shows no picture of the
phone it runs on.

## Other agents asking

A claude.ai connection, an agent with its own key, or a helper HQ launched can ask for a screen too. They use the same
`computer_screen` name over HQ's `/mcp` address, give a `reason`, and you get a card that names the agent, the screen and
that reason. Say yes and that one agent may see and use that one screen for 30 minutes from its next call. Nobody else
rides on it, HQ's own chat included.

The agent's call holds for your answer and carries on by itself, so you need not tell it you approved. It holds for 45
seconds, or up to two minutes if the agent asks; after that it is told you have not answered and calls again. As for HQ's
own chat, a computer that could not use your yes is turned down before you are asked.

- **Looking asks too.** For another agent the card covers seeing as well as clicking, since a picture leaves with it.
- **Paying, sending and deleting ask again**, for exactly those steps, once.
- **Skip permissions does not cover them.** It is about HQ's own chat.
- **Taking over works the same**, and **Stop everything** declines what waits, voids a yes not yet used and ends the control.
- A request waits two hours. A no holds for those two hours.
- It works only through HQ's server. The local stdio server (`hq mcp-serve`) and `hq call` are refused, because your
  Approve button could not be protected from the agent's own clicks there.

A helper's own command line can still reach whatever its sandbox lets it reach. This card is about HQ's screen tool.
Typing into a terminal on a screen runs commands, so a yes is close to handing over the keyboard.

## Limits

- A computer in lockdown refuses both looking and clicking.
- No video codec and no voice yet. Linux computers list only the words HQ can read off the screen, in English.
- A second phone, one HQ does not run on, still needs a computer next to it.
- A display that has switched itself off is woken by the first look, which waits a few seconds for it. A closed laptop
  lid with no other screen has no display to show.
- A locked Mac can stop screen capture. The host keeps the display awake while you are looking, but it does not unlock
  the computer.
- On a Mac, HQ's host has to run in the signed-in desktop session, which `hq host install` from Terminal does. One
  started over SSH has no screen, and says so.
