# Spikes S2, S3 and S4: runbooks for physical phones

> Planning note written 2026-11-29. S2 has been run in part (`backup-on-phone-findings.md`); S3 and S4 have not, so anything that depends on them is an assumption. Check paths and lines before relying on them.

These three spikes need real handsets, so no coding session can run them. Each one ends with a findings note in the repo at `docs/plans/<slug>-findings.md`: the question, what was tried, what happened and what it means for the workstream (brief, "Spikes first"). The slugs are:

| Spike | Findings note | Feeds |
|---|---|---|
| S2 Backup on a phone | `docs/plans/backup-on-phone-findings.md` | WS10 (`backup-on-a-phone.md`) |
| S3 Sideloaded permissions | `docs/plans/sideload-permissions-findings.md` | WS3 (`first-run-for-new-people.md`), WS6 (`automatic-message-capture.md`) |
| S4 Message receiver | `docs/plans/message-receiver-findings.md` | WS6 (`automatic-message-capture.md`) |

Rules for every spike:

- **Never run these steps against a phone's everyday HQ.** `adb uninstall`, `pm clear` and writing into `files/hqhome` destroy real data. Use a spare phone, or a side by side app with its own package id.
- **No personal data in a findings note.** No phone numbers, sender ids beyond the word "allowlisted sender", message text, names, account numbers, IMEIs or serial numbers. Describe a handset as "Android 13, mid range, 4 GB RAM, vendor skin A". Screenshots are cropped to the system dialog and checked for a status bar notification preview before they go in the repo; if in doubt, type the wording instead of attaching the picture.
- **Write the exact words.** For any system screen, copy the title, body and button labels character for character, including the case. WS3 puts these words into the catalogue.
- **Record the build.** The HQ version from Settings, the APK's SHA-256 (`shasum -a 256 <apk>`), and whether it was the release or a debug build.
- Use a vault made of synthetic notes. Never copy a real vault onto a test phone for a spike.

Handsets: at least one Android 13 and one Android 14 phone, mid range (4 to 6 GB RAM, not a flagship). If an Android 15 or 16 phone is at hand, run S3 on it too: restricted settings changed in later releases and WS3 must cover what people will actually hold.

Throughout, `<pkg>` is the installed application id. The stock build uses the value of `hq.appId` (default in `apps/android/app/build.gradle.kts:86`); check with `adb shell pm list packages | grep -i hq`.

---

## S2. Backup on a phone

**Question.** Do `hq backup create` and `hq restore` work in the Android build? How long, how big, what fails? Restore onto a second phone.

`docs/BACKUP.md:13-14` says the Android build of `hq-backup` has never been run on a phone. The Android app already ships a restore path (first run, "Restore", `apps/android/app/src/main/kotlin/example/hq/spike/ui/firstrun/Restore.kt:130`) that runs `libhq.so restore <archive> --into <dir> --passphrase-file|--key-file <file>`, but nothing on the phone runs `hq backup create` except the daemon's scheduled backup when `backup.enabled` is set (`crates/hq-cli/src/commands/start/daemon/tasks_periodic/backup.rs:200`).

### What you need

- Phone A (the "old" phone) and phone B (the "new" phone), both mid range. B is reset or has HQ uninstalled.
- A debug HQ build on A and B (the debug build type stays debuggable on purpose, `apps/android/app/build.gradle.kts:119-121`, so `run-as` works; confirm with `adb shell run-as <pkg> id`). Record that S2 ran on a debug build; step 9 is repeated on a release build if one is at hand, without `run-as`.
- A synthetic vault of realistic size. Make it on a laptop with a short script: 2,000 markdown notes of 1 to 20 KB, 200 tasks created through `hq task` or the web app, 50 images of 200 KB to 2 MB in an attachments folder, so the vault is 150 to 300 MB. Write down the exact counts and total size. Use the same vault for every run.
- A USB cable, `adb`, a stopwatch or `date +%s` before and after.

### Steps

1. **Load the vault on A.** Install HQ on A, finish first run with any working model key, let HQ start. Stop HQ from Settings (or `adb shell am stopservice <pkg>/example.hq.spike.HubService`). Push the synthetic vault: `adb push vault/ /data/local/tmp/vault` then `adb shell run-as <pkg> cp -r /data/local/tmp/vault/. files/hqhome/.vault/`. Start HQ again and wait until the note count in the app matches. Record the note count the app shows.
2. **Record the phone.** `adb shell getprop ro.build.version.release`, `adb shell getprop ro.product.model` (keep only the class in the note, not the model if it identifies anyone), RAM from Settings, free storage before.
3. **Make a key file on A.** `adb shell run-as <pkg> sh -c 'cd files/hqhome && ../../lib/libhq.so backup keygen backup.key'`. If `../../lib` is not the native library dir, find it with `adb shell pm dump <pkg> | grep legacyNativeLibraryDir` and use `<dir>/libhq.so`. Record whether `keygen` worked and the file mode (`ls -l`, expect `-rw-------`).
4. **Time a backup with a key file.** With HQ running (this is the realistic case, the daemon would do it while HQ runs):
   `adb shell run-as <pkg> sh -c 'cd files/hqhome && HOME=$PWD HQ_CONFIG_PATH=$PWD/config.yaml HQ_VAULT_PATH=$PWD/.vault TMPDIR=$PWD/../../cache date +%s; ../../lib/libhq.so backup create --out backups --key-file backup.key; date +%s'`
   Record: start and end time, the exit code (`echo $?`), every line printed, the archive size (`ls -l backups`), peak memory if you can (run `adb shell top -b -n 1 | grep libhq` in a second terminal every few seconds), battery level before and after, and whether the phone got warm.
5. **Time a backup with a passphrase.** Same, but `--passphrase-file pass.txt` where `pass.txt` (mode 600) holds a ten word test phrase. This measures Argon2id at the default 64 MiB, 3 passes (`crates/hq-backup/src/key.rs:28-34`). Record the time difference between steps 4 and 5: that is the key derivation cost on this phone. WS10 freezes its phrase key cost from this number.
6. **Verify on A.** `libhq.so backup verify backups/<file>.hqbak --key-file backup.key`. Record time and output.
7. **Scheduled backup on A.** Add to `files/hqhome/config.yaml` (with `run-as` and a here document):
   ```yaml
   backup:
     enabled: true
     dir: <absolute path of files/hqhome/backups>
     key_file: <absolute path of files/hqhome/backup.key>
     every_hours: 1
     keep: 3
   ```
   Restart HQ. Leave the phone on the desk, screen off, for 3 hours. Record how many archives appear and their times (`ls -l --time-style=full-iso backups`), and the content of `backups/backup-status.json`. Then turn battery saver on and leave it 3 more hours; record the same.
8. **Copy the archive off A.** The archive sits in app private storage, so today a person has no way to copy it out; that gap is what WS10's folder mirror closes, and the findings note says so. For the spike, `adb exec-out run-as <pkg> cat files/hqhome/backups/<file>.hqbak > a.hqbak`, then copy `a.hqbak` and `backup.key` (same way) onto phone B's Downloads with `adb push`. Record the SHA-256 of the archive on both ends.
9. **Restore on B through the app.** Install the same HQ build on B. Open it. On Welcome choose Restore, pick the archive, choose "Use a key file", pick the key file, tap Restore. Time it from the tap to "Your backup is restored." Record every screen and message. Then finish first run (model key) and check: note count, task count, open five named notes and one image, run a search for a word you know is in a note.
10. **Restore with the passphrase on B.** Clear B's app data (`adb shell pm clear <pkg>`), repeat step 9 with the step 5 archive and "Use a passphrase". Record the time.
11. **Failures on purpose**, on B, after clearing data each time, and record the exact message shown:
    - wrong passphrase;
    - right passphrase, archive cut short (`head -c 1000000 a.hqbak > cut.hqbak`);
    - phone almost full: fill B with a large file until less than the vault size is free, then restore;
    - kill the app during restore (swipe it away halfway): reopen, does it resume, start again, or show the old state? Is `files/hqhome/.vault-restoring` left behind (`run-as ... ls files/hqhome`)?
12. **Free storage after**, on A and B.

### What to record (table in the findings note)

| Measure | Phone A (13) | Phone B (14) |
|---|---|---|
| Vault: notes, tasks, images, total MB | | |
| `keygen` works, mode | | |
| Create with key file: seconds, exit code, archive MB | | |
| Create with passphrase: seconds (derivation = difference) | | |
| Peak memory of `libhq.so` during create | | |
| Verify: seconds | | |
| Scheduled: archives in 3 h, in 3 h with battery saver | | |
| Restore with key file in app: seconds, counts match | | |
| Restore with passphrase in app: seconds | | |
| Each forced failure: exact message | | |
| Search works after restore (reindex) | | |

### What each result means for WS10

- **Create and restore both work, under 2 minutes for this vault, Argon2id under 2 s.** WS10 goes ahead as planned: phrase key cost `PHRASE_COST_V1` = the stock 64 MiB, 3 passes, 1 lane.
- **Argon2id at 64 MiB takes more than 3 s, or the process is killed for memory.** Freeze `PHRASE_COST_V1` lower (32 MiB, 3 passes) and record why. The phrase still carries 72 bits, so a lower cost is safe; it only costs time once per backup setup and once per restore (`backup-on-a-phone.md`, "Spike results assumed").
- **`create` fails on the phone** (a missing syscall, `libc` behaviour under the app sandbox, `fsutil::create_private_file` mode handling, the SQLite snapshot). WS10 is blocked until it is fixed: open a task naming the failing call and its message. Do not plan around it in Kotlin.
- **Scheduled backups do not happen with the screen off** (fewer archives than hours). The daemon runs inside `HubService`; if the hourly check does not run, the mirror to the chosen folder in WS10 must also be triggered on app open and on `BOOT_COMPLETED`, and the Backup card must say when the last one ran. If none run at all with battery saver on, WS10 adds a line to the Backup card telling the person to keep battery saver off for HQ, and the "Background" settings page already exists for that (`SettingsBackup.kt`, `BackupWords.Action.OpenBackground`).
- **Restore in the app works but takes over 10 minutes**, or reindex is the slow part. WS10 keeps the `--no-reindex` path out of the first version but shows a progress line; a task is opened to reindex in the background after the first start.
- **A forced failure leaves a half restored state** (a `.vault-restoring` that is reused, or the live vault changed). That is a bug in `Restore.kt` swap logic (`Restore.kt:206`, `swap`) and is fixed before WS10's restore flow is built on it.
- **Wrong passphrase message is not clear.** Expected today: "the passphrase or key is wrong, or the backup was changed or damaged" (`crates/hq-backup/src/error.rs:11-13`), shown after "The backup could not be restored." WS10 replaces it with its own catalogue sentence through a distinct exit code; record the current text so the change can be shown.

---

## S3. Sideloaded permissions

**Question.** On Android 13 and 14, what does a person have to do before a sideloaded app may read messages? Install through the in app updater on a mid range handset. Record each screen and its exact wording.

Background, to be confirmed, not assumed: Android 13 added "restricted settings". An app installed from a file can be refused some sensitive permissions (SMS among them) until the person opens the app's settings page and allows restricted settings. Which install routes trigger it differs by release and by vendor. The HQ app asks for `READ_SMS` only from Settings, Finance (`apps/android/app/src/main/kotlin/example/hq/spike/ui/settings/FinanceScreens.kt:69`); WS6 adds `RECEIVE_SMS`. The in app updater installs with `PackageInstaller` sessions (`update/InstallResultReceiver.kt:14-21`).

### What you need

- An Android 13 phone and an Android 14 phone (and 15 or later if at hand), each reset or with HQ uninstalled.
- Two signed HQ release builds, N and N+1, published through the updater's manifest the way real users receive them (`docs/UPDATE_SYSTEM.md`). N+1 should be offered to N by the updater.
- A second person to read the steps aloud is optional; the point is the screens, not usability.
- Screen recording (the system's own screen recorder) running for the whole run.

### Steps (repeat for each phone and each route)

Routes:

- **Route A, browser.** Download build N's APK in the phone's default browser and open it from the download notification.
- **Route B, files app.** Copy the APK onto the phone with a cable, open it from the Files app.
- **Route C, updater.** Install build N by route A, then let the in app updater install N+1. Then test permissions on N+1.
- **Route D, developer only.** `adb install <apk>`. A comparison point; no real person will do this.

For each route:

1. Uninstall HQ (`adb uninstall <pkg>`), so nothing carries over.
2. Install by the route. Record every screen from the moment the person taps the file: "Install unknown apps" for the browser or Files app (title, body, switch label), the Play Protect screen if one appears (all wording, including "Install anyway" or "More details"), the installer's own screen. Count the taps.
3. Record the install source: `adb shell dumpsys package <pkg> | grep -iE "installerPackageName|installInitiatingPackageName|packageSource|installOriginatingPackageName"`.
4. Record the restricted state: `adb shell appops get <pkg> ACCESS_RESTRICTED_SETTINGS` (no output, `allow` or `ignore`/`deny`).
5. Open HQ, finish first run, go to Settings, Finance, tap the allow button. Record exactly what appears:
   - the normal permission dialog (title, body, buttons); or
   - a "Restricted setting" dialog (title, body, button); or
   - nothing at all (the request returns denied silently). Run `adb logcat -d | grep -iE "restricted|permission"` right after and keep the relevant lines.
6. If restricted: find the way through as a person would. Typically Settings, Apps, HQ, the three dot menu, "Allow restricted settings", then a PIN or fingerprint. Record each screen's title and every label in the order seen, which menu item and where it is (top right three dots, or elsewhere on this vendor's skin), and whether the menu item only appears after the app has tried to ask once.
7. Go back to HQ and tap allow again. Record whether the normal dialog now appears, and whether the grant sticks after a reboot.
8. In the app's system settings page, under Permissions, record what "SMS" shows (allowed, not allowed, the restricted icon).
9. For route C only: after the update to N+1, is the restricted state the same as N had (step 4 again), and does the permission granted on N survive the update?
10. Turn the Finance switch off and on and ask again: does the system ever re-block it?

### What to record (one table per phone)

| Route | Install screens (count, titles) | Install source fields | appops before | What the allow tap showed (exact words) | Way through (each screen, exact labels) | After allow restricted: normal dialog? | Survives reboot | Survives update |
|---|---|---|---|---|---|---|---|---|

Add the vendor skin name only as "vendor skin A/B", and Android version and security patch month.

### What each result means

- **No restriction on any route on 13 and 14.** WS3 builds no gate step; it keeps only the plain words permissions page. WS3 keeps the detection function (`SideloadGate.needed`) so a later Android that adds the gate shows the step, and the step's strings stay in the catalogue. WS6 needs nothing extra.
- **Restricted on routes A and B, not after route C** (an in app update clears it). WS3's gate step explains the path once on first install; the permissions page says "this step goes away after the next update". Unlikely; confirm with step 9.
- **Restricted on A and B, and C keeps it** (expected on 13 and 14). WS3 builds the gate step with the recorded path, one variant per Android version if the menus differ, and a button that opens the app's system settings page (`Settings.ACTION_APPLICATION_DETAILS_SETTINGS`). WS6 asks for both SMS permissions in one request after the gate is passed, so the person sees the gate once.
- **The menu item only appears after the app has asked once.** The gate step must ask first (and expect a refusal), then send the person to settings. `SideloadGate` records "asked once and refused without a dialog" as the trigger.
- **The path differs between vendors on the same Android version.** The gate step shows the stock wording plus one line: "On some phones this is under a different menu name". Record both and file a task for a per vendor variant; do not build per vendor screens in WS3.
- **Even after allowing restricted settings, SMS stays blocked** (some later releases and some vendor skins may require a store install). WS6 automatic capture cannot work on that phone. WS6 stays: chat approved import with the inbox reader also needs `READ_SMS`, so on that phone Finance is unavailable altogether; WS3's permissions page says so in plain words, and the owner decision on distributing through a store is raised.
- **Play Protect blocks or warns hard at install.** Not WS3's problem to solve, but WS3's install guide (not built in WS3, the owner's printed sheet) needs the exact words. Record them.

---

## S4. Message receiver

**Question.** Does a receiver for incoming messages fire when the app is closed, and does battery saving stop it? A small receiver that counts allowlisted messages only. Leave it for 48 hours on a handset.

### Why a separate tiny app

A separate package keeps HQ unchanged, makes "app closed" unambiguous (it has no foreground service, unlike HQ's `HubService`, `apps/android/app/src/main/java/example/hq/spike/HubService.java:251-291`, which keeps HQ's process alive), and the test also covers S3 for `RECEIVE_SMS` on a sideloaded app. If the tiny app's receiver fires with no service, HQ's will too. If it does not, the second half of the run (step 8) checks whether HQ's always running service is enough.

### The receiver (full source; NOT BUILT, NOT RUN)

> **Status: not built and not run.** Written for this runbook only. Nothing here has been compiled. Build it as its own throwaway Android project outside the HQ repo. It never stores or shows message text, a sender, a number or a time of a single message: it keeps counters only. The allowlist ships empty; you add the test sender id on your own machine and never commit it.

Project layout:

```
s4-receiver/
  settings.gradle.kts
  build.gradle.kts
  app/build.gradle.kts
  app/src/main/AndroidManifest.xml
  app/src/main/kotlin/example/s4/Counts.kt
  app/src/main/kotlin/example/s4/SmsCountReceiver.kt
  app/src/main/kotlin/example/s4/MainActivity.kt
```

`settings.gradle.kts`

```kotlin
pluginManagement { repositories { google(); mavenCentral(); gradlePluginPortal() } }
dependencyResolutionManagement { repositories { google(); mavenCentral() } }
rootProject.name = "s4-receiver"
include(":app")
```

`build.gradle.kts`

```kotlin
plugins {
    id("com.android.application") version "8.7.3" apply false
    id("org.jetbrains.kotlin.android") version "2.1.0" apply false
}
```

`app/build.gradle.kts`

```kotlin
plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "example.s4"
    compileSdk = 35
    defaultConfig {
        applicationId = "example.s4.counter"
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = "1"
    }
    buildTypes { getByName("release") { isMinifyEnabled = false; signingConfig = signingConfigs.getByName("debug") } }
    compileOptions { sourceCompatibility = JavaVersion.VERSION_17; targetCompatibility = JavaVersion.VERSION_17 }
    kotlinOptions { jvmTarget = "17" }
}
```

`app/src/main/AndroidManifest.xml`

```xml
<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <uses-permission android:name="android.permission.RECEIVE_SMS" />
    <!-- READ_SMS only to count the inbox for the same senders and window, the ground truth. -->
    <uses-permission android:name="android.permission.READ_SMS" />

    <application android:label="S4 counter" android:allowBackup="false">
        <activity android:name=".MainActivity" android:exported="true">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
        <!-- Exported because the system sends the broadcast; BROADCAST_SMS means only the system can. -->
        <receiver
            android:name=".SmsCountReceiver"
            android:exported="true"
            android:permission="android.permission.BROADCAST_SMS">
            <intent-filter android:priority="0">
                <action android:name="android.provider.Telephony.SMS_RECEIVED" />
            </intent-filter>
        </receiver>
    </application>
</manifest>
```

`app/src/main/kotlin/example/s4/Counts.kt`

```kotlin
package example.s4

import android.app.usage.UsageStatsManager
import android.content.Context
import android.os.Build
import android.os.PowerManager

/**
 * Counters only. No message text, sender, number or per message time is ever written.
 * The allowlist is empty in the source; add the test sender on your own machine, never commit it.
 */
object Counts {
    /** Compared case-insensitively. Example placeholder only: replace locally, do not commit. */
    val ALLOWLIST: Set<String> = setOf("TEST-SENDER-PLACEHOLDER").map { it.lowercase() }.toSet()

    private const val FILE = "s4_counts"
    const val STARTED_AT = "started_at_ms"
    const val ANY = "broadcasts_any"
    const val ALLOWED = "allowlisted"
    const val ALLOWED_COLD = "allowlisted_cold_process"
    const val ALLOWED_SAVER = "allowlisted_power_save_on"
    const val ALLOWED_IDLE = "allowlisted_device_idle"
    const val ONE_TIME_CODE = "allowlisted_one_time_code"
    const val LAST_FIRED_HOUR = "last_fired_hour_index"
    const val BUCKET_PREFIX = "standby_bucket_"
    const val HOUR_PREFIX = "hour_"

    /** True only for the first broadcast this process sees, so "cold" means the system started us for it. */
    @Volatile var processWarm = false

    fun prefs(c: Context) = c.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    fun startIfNeeded(c: Context) {
        val p = prefs(c)
        if (!p.contains(STARTED_AT)) p.edit().putLong(STARTED_AT, System.currentTimeMillis()).commit()
    }

    fun reset(c: Context) {
        prefs(c).edit().clear().putLong(STARTED_AT, System.currentTimeMillis()).commit()
    }

    /** Hours since the run started, so a gap in firing shows up without storing any message time. */
    fun hourIndex(c: Context): Long {
        val start = prefs(c).getLong(STARTED_AT, System.currentTimeMillis())
        return (System.currentTimeMillis() - start) / 3_600_000L
    }

    fun record(c: Context, senders: List<String>, oneTimeCode: Boolean) {
        val p = prefs(c)
        val e = p.edit()
        e.putLong(ANY, p.getLong(ANY, 0) + 1)
        val allowed = senders.any { it.lowercase() in ALLOWLIST }
        if (allowed) {
            val cold = !processWarm
            val pm = c.getSystemService(PowerManager::class.java)
            val hour = hourIndex(c)
            e.putLong(ALLOWED, p.getLong(ALLOWED, 0) + 1)
            if (cold) e.putLong(ALLOWED_COLD, p.getLong(ALLOWED_COLD, 0) + 1)
            if (pm?.isPowerSaveMode == true) e.putLong(ALLOWED_SAVER, p.getLong(ALLOWED_SAVER, 0) + 1)
            if (pm?.isDeviceIdleMode == true) e.putLong(ALLOWED_IDLE, p.getLong(ALLOWED_IDLE, 0) + 1)
            if (oneTimeCode) e.putLong(ONE_TIME_CODE, p.getLong(ONE_TIME_CODE, 0) + 1)
            if (Build.VERSION.SDK_INT >= 28) {
                val bucket = c.getSystemService(UsageStatsManager::class.java)?.appStandbyBucket ?: -1
                e.putLong(BUCKET_PREFIX + bucket, p.getLong(BUCKET_PREFIX + bucket, 0) + 1)
            }
            e.putLong(HOUR_PREFIX + hour, p.getLong(HOUR_PREFIX + hour, 0) + 1)
            e.putLong(LAST_FIRED_HOUR, hour)
        }
        processWarm = true
        e.commit()
    }

    /** Counts allowlisted inbox rows since the run started: one number, nothing else is read out. */
    fun inboxCount(c: Context): Long? = try {
        val since = prefs(c).getLong(STARTED_AT, 0)
        val list = ALLOWLIST.toList()
        if (list.isEmpty()) 0 else {
            val marks = list.joinToString(",") { "?" }
            c.contentResolver.query(
                android.net.Uri.parse("content://sms/inbox"),
                arrayOf("_id"),
                "lower(address) IN ($marks) AND date > ?",
                (list + since.toString()).toTypedArray(),
                null,
            )?.use { it.count.toLong() }
        }
    } catch (_: SecurityException) {
        null
    }
}
```

`app/src/main/kotlin/example/s4/SmsCountReceiver.kt`

```kotlin
package example.s4

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.provider.Telephony

/** Counts. Reads the sender to compare with the allowlist and the body only to test for the one-time-code marker. Stores neither. */
class SmsCountReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Telephony.Sms.Intents.SMS_RECEIVED_ACTION) return
        val parts = try {
            Telephony.Sms.Intents.getMessagesFromIntent(intent)?.toList().orEmpty()
        } catch (_: RuntimeException) {
            emptyList()
        }
        val senders = parts.mapNotNull { it.originatingAddress }
        // The same rule HQ's redactor uses for one-time-code messages (crates/hq-finance/src/redact.rs:32).
        val oneTimeCode = parts.any { (it.messageBody ?: "").contains("<#>") }
        Counts.startIfNeeded(context)
        Counts.record(context, senders, oneTimeCode)
    }
}
```

`app/src/main/kotlin/example/s4/MainActivity.kt`

```kotlin
package example.s4

import android.Manifest
import android.app.Activity
import android.os.Bundle
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView

/** Shows the counters and asks for the two permissions. Never shows a message. */
class MainActivity : Activity() {
    private lateinit var text: TextView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Counts.startIfNeeded(this)
        text = TextView(this).apply { textSize = 16f; setPadding(32, 32, 32, 32) }
        val ask = Button(this).apply {
            text = "Ask for SMS permissions"
            setOnClickListener { requestPermissions(arrayOf(Manifest.permission.RECEIVE_SMS, Manifest.permission.READ_SMS), 1) }
        }
        val refresh = Button(this).apply { text = "Refresh"; setOnClickListener { show() } }
        val reset = Button(this).apply { text = "Start a new run"; setOnClickListener { Counts.reset(this@MainActivity); show() } }
        setContentView(LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            addView(ask); addView(refresh); addView(reset); addView(text)
        })
    }

    override fun onResume() {
        super.onResume()
        show()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        show()
    }

    private fun show() {
        val p = Counts.prefs(this)
        val hours = Counts.hourIndex(this)
        val perHour = (0..hours).joinToString(" ") { h -> p.getLong(Counts.HOUR_PREFIX + h, 0).toString() }
        val buckets = listOf(5, 10, 20, 30, 40, 45, 50).joinToString(" ") { b -> "$b:${p.getLong(Counts.BUCKET_PREFIX + b, 0)}" }
        val granted = listOf(Manifest.permission.RECEIVE_SMS, Manifest.permission.READ_SMS)
            .joinToString(" ") { perm -> perm.substringAfterLast('.') + "=" + (checkSelfPermission(perm) == android.content.pm.PackageManager.PERMISSION_GRANTED) }
        text.text = buildString {
            appendLine("Hours since start: $hours")
            appendLine("Permissions: $granted")
            appendLine("Broadcasts (any sender): ${p.getLong(Counts.ANY, 0)}")
            appendLine("Allowlisted broadcasts: ${p.getLong(Counts.ALLOWED, 0)}")
            appendLine("  of which process was cold: ${p.getLong(Counts.ALLOWED_COLD, 0)}")
            appendLine("  with battery saver on: ${p.getLong(Counts.ALLOWED_SAVER, 0)}")
            appendLine("  in device idle (doze): ${p.getLong(Counts.ALLOWED_IDLE, 0)}")
            appendLine("  one-time-code marker: ${p.getLong(Counts.ONE_TIME_CODE, 0)}")
            appendLine("Allowlisted in inbox since start: ${Counts.inboxCount(this@MainActivity) ?: "no READ_SMS"}")
            appendLine("Per hour: $perHour")
            appendLine("Standby bucket at firing: $buckets")
        }
    }
}
```

The literals in `MainActivity` are fine here: this throwaway project is not HQ and has no catalogue.

### Steps

1. Build the APK on a laptop (`./gradlew :app:assembleRelease`), outside the HQ repo. In your local copy only, put the test sender in `Counts.ALLOWLIST`: for the controlled phase, the number of a second phone you own; for the natural phase, the alphanumeric sender id of the payment messages you expect. Do not commit or paste it into a findings note.
2. Install on the handset by route A of S3 (browser). Record any restricted settings screen for `RECEIVE_SMS` as an extra S3 row.
3. Open the app, tap "Ask for SMS permissions", grant both. Record the handset's battery optimisation state for the app (Settings, Apps, S4 counter, Battery: "Optimised", "Restricted" or "Unrestricted"). Leave it at the default ("Optimised").
4. **Controlled phase (2 to 3 hours).** From the second phone, send one SMS at each of these states, waiting 2 minutes after each, and write down the state and the time on paper (not in the app):
   1. app open in front;
   2. app in background (home button);
   3. app swiped away from recents;
   4. screen off for 30 minutes (doze), then send;
   5. battery saver on, screen off for 30 minutes, then send;
   6. app's battery setting "Restricted", screen off, send;
   7. after a reboot, without opening the app;
   8. after "Force stop" in the app's settings, without opening the app (expected: no count, Android does not deliver to a stopped app).
   After each, open the app and note which counters went up. The per hour and "cold" counters tell you whether the system started the process for the broadcast.
5. Tap "Start a new run". **Natural phase (48 hours).** Leave the phone in normal daily use with the natural sender allowlisted. Battery saver on for at least 12 of the 48 hours (write down when). Do not open the app until the end.
6. At the end, open the app once and record every counter. Compare "Allowlisted broadcasts" with "Allowlisted in inbox since start". Record the per hour line, the standby buckets and the battery used by the app (Settings, Battery usage).
7. Repeat steps 4 and 5 on the second handset (different Android version or vendor skin).
8. **HQ's own service.** HQ already keeps a foreground service running. On the phone that lost broadcasts (if any), install HQ, start it, then install S4 again and send the controlled set while HQ runs. This shows whether the loss is about the tiny app's process or the vendor skin killing receivers. (S4 does not share HQ's process, so this only tells you if the phone is aggressive in general. The answer for HQ itself comes from WS6's own counts once built.)

### What to record

| State | Sent | Counted | Cold | Notes |
|---|---|---|---|---|
| Open, background, swiped, doze, saver, restricted, reboot, force stop | | | | |

Natural phase: allowlisted broadcasts, inbox count for the same window, ratio, hours with zero firing while the inbox has rows, battery percent used.

### What each result means for WS6

- **Fires in every state except force stop, natural ratio at or near 1.** WS6 builds a manifest receiver only, no new foreground service (`automatic-message-capture.md` default). The catch-up read from the inbox on app start covers force stop.
- **Fires except with battery saver or "Restricted" battery setting.** WS6 still builds a manifest receiver only; the Settings screen adds one plain line when battery saver or the restricted setting is detected ("While battery saver is on, payments are added when you next open HQ"), and catch-up on app open and on `BOOT_COMPLETED` fills the gap.
- **Does not fire when swiped away on a vendor skin, but does while HQ's service runs.** WS6 relies on `HubService` being up (it is when HQ is in use). The receiver is still a manifest receiver; the catch-up read is mandatory, not optional, and the status line counts "added late".
- **Does not fire reliably even with a foreground service running.** Automatic capture falls back to the catch-up read only: on app open, on boot and each hour while `HubService` runs, read the inbox since the last mark with the existing reader (`finance/FinanceAndroid.kt:14`). No receiver, no `RECEIVE_SMS`. WS6's "Turning the switch off removes the receiver" test becomes "turning the switch off stops the hourly read".
- **Cold counter is zero but counts match.** The process was already alive each time; the cold start case is untested. Repeat state 3 and 7 until a cold count appears before concluding.
- **One-time-code counter above zero for an allowlisted sender.** Confirms WS6 must drop those before parsing; already planned.
- **RECEIVE_SMS is blocked behind restricted settings while READ_SMS was not, or the other way round.** WS3's gate step must handle both permissions, asked together.
