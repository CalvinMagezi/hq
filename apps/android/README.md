# AgentHQ app for Android

Packages `hq` (as `libhq.so`) with the web UI into one APK. A foreground service runs it as a
child of the app and restarts it with backoff. A debug build can also carry Caddy (as `libcaddy.so`,
from `-Phq.caddy`), which starts only when `files/Caddyfile` exists (see `Caddyfile.example`). A
release does not carry it: nothing can place a Caddyfile without `run-as`, so it would be 16 MB of
every download and update that never runs. `hq` reads its settings from
`files/hqhome/config.yaml`.

Build (Android Studio's JDK or any JDK 17+, Android SDK with platform android-36). Gradle wraps itself:

```bash
export JAVA_HOME=<a JDK 17 or newer> ANDROID_HOME=<the Android SDK>
cd apps/android
./gradlew :app:assembleDebug :app:testDebugUnitTest :app:lintDebug      # what CI runs; no hq inside
./gradlew :app:assembleDebug \
  -Phq.bin=<hq aarch64-linux-android> -Phq.web=<apps/hq-web/dist/client> \
  -Phq.keystore=<the signing key>                                          # the APK for a phone
  # add -Phq.caddy=<caddy linux arm64> to a debug build that should run a Caddyfile
```

Build `hq` with `--no-default-features --features telegram,suite,tunnel,bridge,speak` (the CI recipe in `.github/workflows/android.yml`): the pairing
screens need `hq bridge run`. Scanning a pairing code uses CameraX and ZXing (both Apache-2.0, no Google
Play services). `-Phq.appId=<id>` builds a copy that installs beside the real app for a phone test with its
own data; it is not for a release, and the default id (`online.agenthq.app`) is what updates the installed app.

The `hq` binary must be built from 2026-10-08 or later: the standby start passes `hq web --supervised`, which keeps the web token out of `hq.log`, and an older binary exits on the unknown flag.

The `-P` paths must be absolute and must exist, and hq, the web app and the key come together: the build stops if one is
missing or wrong, so it cannot produce an APK without hq or signed with the wrong key. Put them in
`~/.gradle/gradle.properties` if you build often; never in the repository.
The APK is `app/build/outputs/apk/debug/app-debug.apk`. It is a debug build on purpose: the debuggable
flag lets `adb shell run-as` place certificates, the Caddyfile and a restored vault in the app's
private directory (those `run-as` commands below work on this build only). The cost is that anyone
with `adb` access to an unlocked phone can run as the app, so keep USB debugging off when you are not using it.
The keystore needs a key with alias `debug` and the password `android`, for store and key. Android's own
`~/.android/debug.keystore` uses another alias, so the build fails with it. Make a throwaway one outside the
repository: `keytool -genkeypair -keystore <path> -alias debug -storepass android -keypass android
-keyalg RSA -keysize 2048 -validity 10000 -dname CN=test`.

A debug build only updates a phone that runs a debug build signed with the same `-Phq.keystore`
(keep that file and back it up); without it Gradle uses its own debug key, which suits CI and a throwaway emulator.

## Release builds and the update channel

The app id is `online.agenthq.app` and is fixed. The code keeps the Kotlin package `example.hq.spike`
(the `namespace`), which is not the app id; nothing reads the package name at run time, the shortcuts
and the file provider follow `applicationId`. A phone that ran the old `example.hq.spike` build keeps
that app beside this one; they do not share data.

A **release** build (`:app:assembleRelease`) is what people install. It is not debuggable, its Kotlin and
library code is shrunk by R8 with names kept (`app/proguard-rules.pro`), and it needs `-Phq.bin` and
`-Phq.web` like a phone build (and refuses `-Phq.caddy`). Gradle builds it **unsigned** and has no way to
sign it: a build runs plugins and libraries from the internet, and the release key cannot be replaced.

```bash
./gradlew :app:assembleRelease -Phq.bin=... -Phq.web=... \
  -Phq.versionCode=<a number higher than the last release> -Phq.versionName=<version>
```

**Do not make a release locally.** CI does it: `.github/workflows/release.yml` builds `hq` for Android
(`android.yml`), builds the web app and the APKs in a job with no secrets, and hands the unsigned APKs to
"Sign Android APK". That job builds nothing. It checks each APK against the hash the build job reported,
signs it with `scripts/release/android-sign.sh` from the `release` environment's secrets
`ANDROID_RELEASE_KEYSTORE_B64`, `ANDROID_RELEASE_KEYSTORE_PASSWORD` and `ANDROID_RELEASE_KEY_ALIAS`,
and fails unless `scripts/release/android-check.sh` finds the release certificate and the app id.
`versionCode` is the run number of the release that built the APK and `versionName` its version: an APK
whose inputs did not change keeps both and is attached to the newer release again (see "The HQ engine
package"), and the manifest's `release` field names the release itself. A third job signs
`android-channel.json` (`{ version, versionCode, url, sha256, minSdk }`) with the release's minisign key and
attaches it, the APK (`agent-hq-android.apk`) and its `.sha256` to the release. The Promote workflow
copies that manifest to `channel-stable`, which is the repository's latest release.

The release certificate's SHA-256, which `apksigner verify --print-certs` must show on every release:

```text
FC:6B:48:A7:9F:DC:3D:EA:90:45:86:4B:7A:09:A0:F9:CC:99:2C:B2:40:66:A3:D6:43:91:FF:41:2A:07:29:5A
```

**The key is permanent.** Only an update signed by the same key as the installed app is accepted, and
uninstalling deletes the vault, the Keystore key and the signed-in sessions. Keep a copy of the keystore
off GitHub and off the build machine; if it is lost, every phone has to uninstall to move to a new key.

### Changing a dependency

`gradle/verification-metadata.xml` lists the SHA-256 of every plugin and library Gradle downloads, and a
build stops at a file that is not in it or does not match. After changing a version, add the new files:

```bash
./gradlew -M sha256 help :app:assembleDebug :app:lintDebug :app:testDebugUnitTest :app:assembleRelease ...
```

with the tasks `android-app.yml` runs, then read the diff: it should name only what you changed and what
that pulls in. A changed hash for a version that was already listed is a warning, not something to accept.

### Updating inside the app

Settings, Backup and about, has "Check for updates", and the hub service checks every six hours while it
runs. A check only records what it found; the owner taps "Install update", then Android asks to confirm.
The app fetches `releases/latest/download/android-channel.json` and its `.minisig` (stable), or the
`channel-main` release's copy when "Follow every build of main" is on. It trusts the manifest only
when `libhq.so update verify-file` accepts the signature against the release key compiled into `hq`
(no signature code in Kotlin), and trusts the APK only when its SHA-256 equals the one in that signed
manifest and the manifest's URL is a release asset of this repository. A build is newer only by `versionCode`.
Android itself then refuses an APK signed with any other key. The first install needs "Install unknown apps"
turned on for the browser or file manager; the app asks once for its own updates.

A refused or stopped install keeps the checked file, so the next try downloads nothing, and Android's own reason is
shown under the line that says what happened (and logged as `hq-update` or `hq-secondary-update`). No install waits
for ever: an unanswered one ends after five minutes, an untapped confirm after thirty, and a session left by an
earlier run of the app is dropped when the owner taps again.

### The HQ engine package

`online.agenthq.engine` (module `:engine`) holds `libhq.so` and the web files and nothing else: no code, no
icon, signed with the same key. Updating it restarts only `hq`, so the app stays open. The app runs the
engine's `hq` when the package is installed, is newer than the app, is allowed by the manifest
(`engine.minApp`) and answers `--version`. In every other case it runs the copy inside its own APK.

Android will not install an older version over a newer one, so going back is not an install. The app just
runs its own copy again: by hand in Settings > Update, by itself after `hq` stops three times within a
minute of starting, or for every phone when the manifest lists the engine under `withdrawn`. The app's
own copy can always open the database because a change to the schema also rebuilds the app.

`scripts/release/android-inputs.sh` and `android-reuse.sh` decide which APKs a release has to rebuild; an
unchanged one is attached again with its old version code, so phones are not offered it. Setting the
repository variable `ANDROID_ENGINE` to `off` goes back to the old way: the next release builds the app
anew and names no engine, so phones run the `hq` inside the app.

## The native shell (in progress)

`ShellActivity` is the Kotlin and Jetpack Compose app described by the mobile design (page 3): the same
two bars on every main screen, three places on the bar (Vault, a raised Chat button, Inbox; Tasks and Helpers
open from Settings, an Inbox item, search or a link), Back
from any place to Chat and then out. It is the launcher screen. The WebView app (`MainActivity`) stays as a
fallback that only adb can open: `adb shell am start -n online.agenthq.app/.MainActivity`. Open the shell on
one place with `adb shell am start -n online.agenthq.app/.ShellActivity --es place chat --ei badge 3` (no `-S`:
that force-stops the app and hq with it).

Sizes, colours and type come from the design's own stylesheet, one value for one value (dp are the
design's px): `ui/theme/HqTheme.kt` holds the MTS tokens and type styles, `ui/shell/Icons.kt` the icons
from the same SVG paths, `ui/shell/HqShell.kt` the bars. Clear Sans (Apache 2.0, `licenses/`) is bundled.
`drawable-nodpi/hq_mark.png` is the mark embedded in the design. On a real phone the status and
navigation bar insets replace the design's fixed 28 dp and 16 dp, so the bars can sit a few dp
higher or lower than the board.

## Hey HQ: the phone's assistant

AgentHQ can take Google's place as the phone's assistant. The app offers it on the last first-run step and in
Settings, Phone assistant, which open Android's own page (Digital assistant app, AgentHQ) and read the answer
back; it is optional and checked live, never stored. Holding Home (or the assist gesture) then opens a voice sheet over whatever is on
screen. It does not open over the lock screen (unlock first): the signed `lockScreenAssistant` switch is off, and Settings
says so. Stop only stops; closing the sheet keeps a running answer in the chat (Open in chat). It listens, shows what it heard, sends those
words to HQ's chat with a note asking for a short plain-text answer, and shows the reply as it streams
("Looking it up" while HQ runs a tool first). Answers on this sheet are text only; HQ speaks in a talk (below). Tap the button to stop listening early, to interrupt the reply, or to ask a follow-up in the same
chat. On a Galaxy A32 the side key opens only the power menu, so hold Home there.

What stays on the phone: the audio and its recognition (sherpa-onnx with the Kroko English streaming model,
CC-BY-SA 4.0, chosen after a real-voice test where the smaller LibriSpeech model lost first words and
technical terms), and the screen. For HQ the microphone is open only while the
sheet is showing (another app's dictation, below, opens it for that app); audio is read in 100 ms pieces,
decoded and dropped, never written. The assistant turns off
Android's assist data and screenshot, so the screen's text is never copied into the app. What leaves the
phone: the words of the request, to whatever chat model HQ is configured with, exactly as a typed message.

An assistant has to name a recognition service, and some phones then make it the default speech recogniser
(the A32 on One UI 5 kept Google's). So `OnDeviceRecognitionService` is a real recogniser on the same
on-device model, not a stub: any app that reaches it gets working dictation that stays on the phone. Android
lets in only apps that hold the microphone permission. Before the models are downloaded it answers
"language unavailable".

People open with "Hey HQ" out of habit; the recogniser has never learned "HQ" and writes it as "Ue",
"Ahq" and so on, so `voice/Invocation.kt` takes that greeting off the start before the question is sent.

The speech model (57 MB) is downloaded once, after the owner taps Download in the voice sheet, from the
sherpa-onnx releases on GitHub. It is one job on the shared download engine (`download/`), so it asks before
using mobile data or a paid Wi-Fi, resumes, and shows in the Downloads notice. The archive has a pinned
SHA-256 in `voice/VoiceModels.kt`, and only the named files are unpacked into `no_backup/voice/`. When it
lands the sheet says so and waits for a tap: nothing listens by itself. Settings, Speech model deletes it, and HQ's voice with it. The download sends nothing about the owner. Logcat gets
the sheet's phase changes with a clock (`adb logcat -s HqVoice`), never the words.

Test it beside the real app without touching it: `./gradlew :app:assembleDebug -Phq.appId=online.agenthq.voicetest`,
install with `adb install -r -g`, then `adb shell cmd role add-role-holder android.app.role.ASSISTANT
online.agenthq.voicetest 0` and `adb shell input keyevent 219`. That copy has no hq, so a request ends with
"HQ is not answering". Note the assistant settings first (`settings get secure assistant`,
`voice_interaction_service`, `voice_recognition_service`): uninstalling an assistant does not fall back to
Google, so put the old holder back with the same `add-role-holder` command.

## Talk with HQ

The voice sheet's Talk with HQ button opens a talk: HQ answers out loud and the two of you go on (`docs/LIVE_TALK.md`).
The code is in `talk/`, in parts that run without Android so tests can drive them with recorded speech:

- `TalkTurns.kt` decides when somebody has finished, `TalkEngine.kt` hears, waits and speaks, `TalkSession.kt` is one talk.
- `PhononVoice.kt` is HQ's voice (Phonon, 65 MB), made by `hq speak` as a process of its own and heard while it is made.
- `TalkSherpa.kt` holds the other models: the speech model above, Silero (tells speech from noise, 0.6 MB) and Supertonic, the
  voice from before, for a phone that has it and is too slow for Phonon. `TalkParts.kt` fetches the voice and Silero with pinned
  SHA-256 sums, on a tap. Settings, Speech model shows what the voice takes and deletes it alone.
- `TalkSound.kt` is the microphone and the speaker, `TalkTiming.kt` every wait in one place.
- HQ on the phone runs the talk over `/api/talk/live` (words only) and one of the owner's computers lends its quick model.

The microphone is open only while the talk's screen is in front: `onStop` ends the talk, and HQ saves it. sherpa-onnx calls
back into `GoOn` by name, so `proguard-rules.pro` keeps it. `TalkLiveTest` runs the real models, and a whole talk through a
real HQ, on a computer; what it needs is at its top. What only a real phone can settle is in
`docs/techdebt/phone-talk-first-guesses.md`.

## Name, icon and notifications

The launcher label is `AgentHQ` (the package id is `online.agenthq.app`, so an update keeps the data).
The icon reuses the web app's own artwork: the adaptive icon's foreground is `hq-icon-maskable-512.png`
on the manifest's background colour, with a monochrome layer for themed icons, and the notification
glyph is a white silhouette of the same mark at the five densities, so the launcher icon and the
notification icon are one mark. Regenerate them from `apps/hq-web/public/icons/` if the artwork changes.

HQ's web push needs a browser push service, which a WebView does not have, so the app does its own:
every 20 seconds `Alerts` asks the local `hq` for unread notifications (approvals waiting on you and
`notify_owner` messages) and posts each new one as an Android notification on the **Needs you** or
**Updates** channel; tapping one opens the matching place in the app. The first poll after an install
only records what is already unread.

If your HQ runs on a server, the app can ask it too: Settings, Notifications, **Your HQ on a server**
takes its address (https only) and a one-time code from Settings, Devices on that HQ, and signs the
phone in like any other device (`ServerHq`; the device token is sealed with the app's Keystore key).
The app keeps a socket to that HQ that carries only "what waits has changed" (`ServerLink`,
`/ws?only=waiting`), and on that word reads the list, so a new request shows within seconds. While the
socket is up the list is otherwise read every five minutes; without it (or with an older HQ) once a
minute. Each read sends the ETag of the last answer, so a list that has not changed costs a bodiless
304 on mobile data. Its questions get the same buttons, and an answer goes back to
the HQ that asked; tapping one opens that HQ's web app.

When HQ could read the dialog a coding agent waits at, the notification says what it asks and the
command or path it is about, and offers **Allow once** (only when the agent has a plain yes-once
answer) and **Decline**. The app does not read the agent's screen or type keys for these: it posts the
choice to `/api/notifications/{id}/answer`, and the server answers that dialog and no other, never with
a "don't ask again" option. Already answered (on another device, or the agent moved on) shows as such.
An older server, or a dialog HQ cannot read, keeps the previous behaviour. Signing the phone out there (Settings, Devices,
or Sign out everywhere) stops it, and the app says so once; Disconnect stops it on the phone. Alerts arrive while the app's service is running and `hq` is up, within about 20
seconds; they need no Google services. Web push for browsers and Home Screen apps is a separate
server setting (`web_push.enabled`) and is not needed for this app. Android 13 asks once for the
notification permission; also turn off "Remove permissions if app is unused" for the app, or Android
can revoke it after months without opening it.

## Credentials and the mode flag

A phone with nothing set up opens a first-run flow in the app (`ui/firstrun/`): an AI service key, optional
Telegram and Discord bot tokens, then Start. Restoring a `.hqbak` backup is the other way in. Nothing
needs `adb`. Each credential is encrypted under a key in the Android Keystore as soon as it is saved
(`SecretStore.put`) and is never written to a plain file, a log line or an Intent extra. A name must end in
`_API_KEY` or `_TOKEN` and follow the same rule as a `secrets.in` line (`HubConfig.entryProblem`), and
`HQ_WEB_AUTH_TOKEN` is reserved. Settings, "Keys on this phone", lists the stored names (never the values) and
adds, replaces or removes one; `hq` restarts to read the change.

The flow saves only which step the person is on (`firstrun` preferences), never a credential, so it resumes
after a kill. It is skipped when a model key is already stored or the app had already started `hq` before the
flow existed, so an upgrade and an `adb`-provisioned build are not asked again. A stored
`HQ_RELAY__TELEGRAM_TOKEN` or `HQ_RELAY__DISCORD_TOKEN` also sets that relay's `*_ENABLED` for the `hq` child
(`HubConfig.relaySwitches`), because a relay stays off until switched on.

"Other OpenAI-compatible" saves a `custom` backend (endpoint, optional model, `credential_env:
CUSTOM_API_KEY`) in `files/hqhome/config.yaml` after a comment marker, and refuses to touch a file that
already has its own top-level `backends:`.

Restore (`ui/firstrun/Restore.kt`) copies the backup and the passphrase or key file into the cache, holds
`hq` stopped (`HubService.holdHq`), runs `libhq.so restore <file> --into files/hqhome/.vault-restoring
--passphrase-file|--key-file <file>` with a cleared environment, and swaps the folder in for `.vault` only on
success. The passphrase is never an argument; its file is mode 0600 and is zeroed and deleted afterwards.

The run mode: `hq` starts as standby (the web app only, no relays and no scheduler) and the Start step writes
`active` into `files/mode` and restarts it to run `hq start all`; the notification then says so. Do that
only on one machine at a time: a second daemon on a copy of the same data would poll the same bots
and fire the same schedules.

### For development builds

`adb` still works, for a phone you drive from a computer. Put the credentials in a plain file and push it
into the app's private folder; the app seals each value the next time it starts `hq`, then overwrites the
file with zeros and deletes it. Write to a temporary name and rename, so a restart cannot read half a file.
Use two `adb` calls: `adb exec-in` ends its shell when the input ends, so anything chained after the
`cat` does not run:

```bash
# secrets.in: NAME=value per line; '#' comments; NAME= (empty) removes a stored name
#   HQ_RELAY__TELEGRAM_TOKEN=...
#   COPILOT_GITHUB_TOKEN=...
adb exec-in "run-as online.agenthq.app sh -c 'cat > files/secrets.tmp'" < secrets.in
adb shell "run-as online.agenthq.app sh -c 'chmod 600 files/secrets.tmp && mv files/secrets.tmp files/secrets.in'"
adb shell "run-as online.agenthq.app sh -c 'kill \$(pidof libhq.so)'"   # the supervisor restarts hq and imports
```

Switches that `hq` reads from the environment (`HQ_MCP_DEV_NO_AUTH`, `HQ_BIN_PATH`, ...) and non-secret
settings such as chat ids belong in `files/hqhome/config.yaml`. The vault, config path, web token, bind
address and port are applied after the credentials, so a credential cannot change them. A link, a directory
or a file over 64 KiB at `secrets.in` is refused and removed without being read. A push that stops half way
leaves `files/secrets.tmp` holding plaintext; delete it and push again. Stored names that the rule no
longer allows (from an older build) are dropped when `hq` starts. `adb logcat -s HQHUB` shows the names
imported and `hq mode`, never a value. To run active from `adb`, write `active` into `files/mode` and
restart `hq`.

`./gradlew :app:testDebugUnitTest` runs the parsing and file checks (`HubConfigCheck`, wrapped in a JUnit
test). `:app:lintDebug` runs Android Lint's `NewApi` check against `minSdk` 26, so a call to an Android
or Java API added after Android 8 fails the build instead of crashing Android 8 to 10 (APIs that D8
backports, such as `List.of` and `String.repeat`, are fine). CI does both. The service and the Keystore code have no automated
test; the checks cover the logic moved into `HubConfig`.

## Reading HQ's own reports from the phone

`scripts/phone-hq.sh` reads the counts-only reports from the phone's HQ over the bridge
(`docs/PAIRING.md`): the phone computes them and only the JSON comes back. A release build is not
debuggable, so `run-as` cannot reach the app's files; the script signs the computer in as a device
instead, with a one-time code from the phone's Settings, Devices.

```sh
scripts/phone-hq.sh signin <code>         # once; the token stays in ~/.hq/phone-report-token (mode 600)
scripts/phone-hq.sh adoption              # how HQ is used: capabilities, corrections, return visits
scripts/phone-hq.sh offers replay --days 56   # how often offers appear, phase 1 rules beside the tuned ones
scripts/phone-hq.sh signout
```

They call `GET /api/adoption` and `GET /api/offers/replay`, which need the web token or a device
token (no MCP key reaches them). `HQ_PHONE_URL` points the script elsewhere than the bridge's
`http://127.0.0.1:47480`. Do not pull `vault.db` or chats off the phone to read them elsewhere
(`docs/security/ADOPTION_DATA.md`).

## The HQ home screen package

`online.agenthq.home` (module `:home`) and `online.agenthq.keys` (module `:keys`) are separate apps built without network permissions and signed with the hub's release key. Each release includes `agent-hq-home-android.apk` and `agent-hq-keys-android.apk` with their SHA-256 files. Verify the signed `android-channel.json` and use its `home` and `keys` entries to check the APKs before installing them. Promotion verifies both APKs when present. The manifest's top-level withdrawal and rollout policies apply to each package.

Settings > Update offers upgrades for installed secondary packages. With automatic updates on, Android 12 or later, and a package the hub installed before, the hub installs them itself while the screen is off. Otherwise tap the package's update button to start the download, then confirm the installation in Android. The hub verifies the downloaded APK's size, hash, package ID and version code before handing it to Android.

HQ Keys capitalises the first letter in a text field and after sentence breaks by default. It follows the field's capitalisation settings and skips automatic capitalisation in password, email and URL fields. There is no hide key: the back gesture or back button puts the keyboard away, as does Send in chat and the Search key in search. The spacebar takes the room that key used, and the keys are 54 dp tall.

**Typing.** A tapped key flashes HQ green. A key types when its finger lifts or when the next key is touched, so overlapping thumbs keep their order. Holding backspace repeats and then takes whole words, two spaces give a full stop, and tapping shift twice locks capitals. Holding a letter types the mark in its corner, and sliding along the space bar moves the cursor (not in password fields, whose text is never read). HQ Keys' own screen shows how long it takes to handle a key press on that phone.

**Spelling.** HQ Keys corrects offline. A strip above the keys shows the word you are typing in quotes (when it is not in the word list), corrections and longer words that start with it; tap one to replace the word and add a space. On a space or punctuation it fixes a word on its own only when one reading is clearly likelier than the letters as typed: it weighs how close the keys are, how common each word is and how often it follows the word before it (so "could ypu" reads as "could you"), and it splits a missed space bar ("couldyou"). A real word is never changed, however rare, and a name, slang or a Luganda word is usually left as typed; Backspace straight after puts the word back as typed, and it is left alone from then on. A word typed twice counts as one of your own, unless it is plainly a slip for one of the very commonest words. It puts the apostrophe back in words such as "don't" and "how're", fixes a missed space ("alot"), a held shift ("THe") and the capital on days and months. Some slips only show beside the next word ("its a", "were going", "could of", "their is"), so those are fixed when that word is finished, from short fixed lists that leave "we were going" and "its tail" alone. Backspace straight after undoes any of them. A slip from these lists is fixed however often it was typed before; taking the fix back once keeps the word. It stays off in password, email, URL, number and no-suggestions fields, and never corrects capitalised names, acronyms (a held shift aside), words with digits, URLs or email addresses. The word list is bundled (about 40,000 words, `lexicon/src/main/res/raw/words_en.txt`, shared with the app, plus `words_extra.txt` beside it: places, everyday Luganda and Swahili, chat and work words, written with the capitals they should have) and loaded on a background thread on first use. Which word follows which (`keys/src/main/res/raw/pairs_en.bin`) and a filter of rarer real words (`rare_en.bin`) are made from the same source by `scripts/keys-english-data.py`; `CorrectionQualityTest` measures the whole on simulated typing.

**What it learns.** Words of yours (after two uses) and which word usually follows which, as plain counts in the app's private storage, which is never backed up. Nothing is learned from the fields named above or from fields that ask for no personalised learning, only letters are kept, and "Forget learned words" on HQ Keys' screen erases it.

**Clipboard.** The button left of the strip lists recent copies for an hour and pinned ones until removed. It leaves out what looks like a password, a one-time code or PIN, a key, a card number or a recovery phrase, and anything an app marks as private. A password made of ordinary words copied from an app that does not mark it cannot be told from any other sentence.

**Voice.** The mic button writes what you say into the box, using the speech model in the HQ app. It needs Android 12 or newer, the model downloaded in HQ, the microphone allowed for both apps, and both apps signed with the same key. HQ Keys itself holds no model and has no network permission, which the build checks.

NOTICE: the HQ Keys word list is derived from the SymSpell English frequency dictionary (`frequency_dictionary_en_82_765.txt`, MIT licence, Wolf Garbe), which intersects Google Books Ngram word frequencies (CC BY 3.0) with SCOWL, the Spell Checker Oriented Word Lists (permissive SCOWL licence). The top 40,000 lowercase entries were kept, ordered by frequency, with the counts dropped. `pairs_en.bin` is derived from the same project's bigram dictionary (`frequency_bigramdictionary_en_243_342.txt`, from Google Books Ngram, CC BY 3.0) and `rare_en.bin` from the rest of the frequency dictionary.
