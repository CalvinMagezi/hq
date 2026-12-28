package example.hq.spike.update

import example.hq.spike.download.DlState
import example.hq.spike.download.Downloads
import example.hq.spike.download.Item
import example.hq.spike.download.Rebuilt
import example.hq.spike.measure.DataPurpose
import example.hq.spike.R
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.os.Build
import android.util.Log
import java.io.File
import java.io.IOException
import java.security.MessageDigest
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import okhttp3.OkHttpClient
import okhttp3.Request
import example.hq.spike.HubService
import example.hq.spike.engine.HqBinary
import example.hq.spike.voice.VoiceEngines

/**
 * Updates without the Play Store. The channel manifest is trusted only after `libhq.so update verify-file` accepts its minisign signature
 * (the release key is compiled into that binary, and the check always runs the app's own copy, never the engine's); the APK is trusted only because its SHA-256 is in that signed manifest. Android then checks
 * the APK's own signature against the installed one, so a build signed with another key can never replace this app.
 * The owner starts every download and install; a check only sets [state]. The APK comes over the shared download engine, so it asks
 * before spending mobile data, resumes after a cut, and is checked against the signed size and hash before anything uses it.
 */
object Updater {
    private const val TAG = "hq-update"
    private const val PREFS = "update"
    private const val KEY_CHANNEL = "channel"
    private const val KEY_LAST_CHECK = "last_check"
    private const val DIR = "update"
    private const val APK_NAME = "agent-hq-android.apk"
    private const val ITEM_ID = "update"
    private const val VERIFY_WAIT_SECONDS = 20L
    private const val FIRST_CHECK_MS = 10L * 60 * 1000
    private const val WATCH_POLL_MS = 60L * 60 * 1000
    private const val PAGE_CHECK_MS = 60L * 60 * 1000
    private const val SNOOZE_MS = 7L * 24 * 60 * 60 * 1000
    private const val DAY_MS = 24L * 60 * 60 * 1000
    private const val BUFFER_BYTES = 64 * 1024
    private const val REQUEST_CODE = 7001
    private const val KEY_SEQ = "highest_seq"
    private const val KEY_PATCH_FAILED = "patch_failed_code"
    private const val KEY_BUCKET = "bucket"
    private const val KEY_OFFERED = "offered_code"
    private const val KEY_SAVE_COPY = "switch_save_copy"
    private const val KEY_START_COVER = "switch_start_cover_removal"
    private const val KEY_LOCK_ASSIST = "switch_lock_screen_assistant"
    private const val KEY_LOCK_OFF_MODELS = "switch_lock_screen_assist_off_models"
    private const val KEY_PENDING = "pending_code"
    private const val KEY_INSTALLING = "installing_code"
    private const val KEY_INSTALLING_NAME = "installing_name"
    private const val KEY_INSTALLED_AT = "installed_at"
    private const val KEY_INSTALLED_NAME = "installed_name"
    private const val KEY_OPENED = "opened_code"
    private const val KEY_SNOOZE_CODE = "snooze_code"
    private const val KEY_SNOOZE_UNTIL = "snooze_until"
    private const val KEY_AUTO = "auto_when_away"
    private const val KEY_AUTO_AT = "auto_installed_at"
    private const val KEY_AUTO_SIGNED = "switch_auto_install"
    private const val KEY_OPEN_AT = "installing_open_at"
    private const val KEY_SESSION = "install_session"
    private const val KEY_INSTALL_AT = "install_at"
    private const val BUSY_RETRY_MS = 5L * 60 * 1000
    private const val NO_SESSION = -1
    private const val KEY_N_CODE = "notice_code"
    private const val KEY_N_FIRST = "notice_first"
    private const val KEY_N_LAST = "notice_last"
    private const val KEY_W_NOTICED = "withdrawn_noticed"
    private const val BUCKETS = 100
    private val BUSY_PORT = example.hq.spike.BuildConfig.HQ_PORT
    const val ACTION_RESULT = "example.hq.spike.update.RESULT"

    /** A line the owner sees once: [id] is a catalogue sentence and [arg] fills its one placeholder. */
    data class Line(val id: Int, val arg: String? = null)

    /** What the Update page and the About rows show beyond [state]. */
    data class Facts(
        val installedVersion: String = "",
        val installedBuild: Long = 0,
        val release: String = "",
        val checkedAt: Long = 0,
        val installedToday: String? = null,
        val canInstall: Boolean = true,
    )

    private val flow = MutableStateFlow<UpdateState>(UpdateState.Idle)
    val state: StateFlow<UpdateState> = flow

    /** The blue dot on the gear: an update is ready and its page has not been opened. */
    private val dotFlow = MutableStateFlow(false)
    val dot: StateFlow<Boolean> = dotFlow

    /** True while "Not now" hides the dot and the card for this version. */
    private val hiddenFlow = MutableStateFlow(false)
    val hidden: StateFlow<Boolean> = hiddenFlow

    private val lineFlow = MutableStateFlow<Line?>(null)
    val line: StateFlow<Line?> = lineFlow

    fun clearLine() { lineFlow.value = null }

    @Volatile private var app: Context? = null
    @Volatile private var current: ChannelManifest? = null
    @Volatile private var forceStop = false
    @Volatile private var listening = false

    /** True while the download in flight was started by the updater itself: it waits for the owner to be away instead of installing at once. */
    @Volatile private var autoDownload = false
    private val autoBusy = java.util.concurrent.atomic.AtomicBoolean(false)

    /** Android's confirm screen for the install session in flight, kept so one tap can show it again. Never saved: an intent does not outlive the process. */
    @Volatile private var confirmIntent: Intent? = null
    @Volatile private var installTask: java.util.concurrent.ScheduledFuture<*>? = null
    @Volatile private var autoTask: java.util.concurrent.ScheduledFuture<*>? = null
    private val scheduler = java.util.concurrent.Executors.newSingleThreadScheduledExecutor { r -> Thread(r, "hq-update-auto").apply { isDaemon = true } }

    private val http = OkHttpClient.Builder()
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .build()

    fun channel(context: Context): UpdateChannel = UpdateChannel.of(prefs(context).getString(KEY_CHANNEL, null))

    @Synchronized fun setChannel(context: Context, channel: UpdateChannel) {
        SecondaryPackage.entries.forEach { SecondaryUpdater.forPackage(it).clearOffer() }
        prefs(context).edit().putString(KEY_CHANNEL, channel.id).putLong(KEY_LAST_CHECK, 0).remove(KEY_PENDING).apply()
        dropSaved(context)
        set(context, if (UpdateLogic.enabled()) UpdateState.Idle else UpdateState.Off)
    }

    /** Runs in the service's own thread: loads what was saved, first asks ten minutes after the start, then every six hours. */
    fun watch(context: Context, alive: () -> Boolean) {
        begin(context)
        if (!sleep(FIRST_CHECK_MS)) return
        while (alive()) {
            if (UpdateLogic.due(prefs(context).getLong(KEY_LAST_CHECK, 0), System.currentTimeMillis())) check(context)
            retryDownload(context)
            tryAuto(context)
            SecondaryPackage.entries.forEach {
                try { SecondaryUpdater.forPackage(it).tryAuto(context) } catch (e: RuntimeException) { Log.w(TAG, "auto update stopped: ${e.javaClass.simpleName}") }
            }
            if (!sleep(WATCH_POLL_MS)) return
        }
    }

    /** An update fetched by itself that gave up on a bad connection is tried again, within the hour. */
    private fun retryDownload(context: Context) {
        val m = current ?: return
        if (flow.value !is UpdateState.Downloading || !autoAllowed(context, m)) return
        val download = Downloads.get(ITEM_ID)?.takeIf { it.state.value is DlState.ServerFailing } ?: return
        val env = example.hq.spike.download.AndroidDownloadEnv(context)
        if (!UpdateLogic.autoDownloadOk(env.net(), env.askAnyNetwork())) return
        autoDownload = true
        download.requestByItself()
    }

    private fun sleep(ms: Long): Boolean = try { Thread.sleep(ms); true } catch (_: InterruptedException) { false }

    /** At the hub's start: an install that went through is told, and a checked update saved on disk comes back without the network. */
    fun begin(context: Context) {
        app = context.applicationContext
        listenToDownloads()
        if (!UpdateLogic.enabled()) { set(context, UpdateState.Off); return }
        settleInstalled(context)
        dropStaleSession(context)
        reloadSaved(context)
        if (flow.value is UpdateState.Downloaded) scheduleAuto(context, UpdateLogic.AUTO_AWAY_MS)
    }

    private fun listenToDownloads() {
        if (listening) return
        listening = true
        Downloads.listen { item, s -> if (item.id == ITEM_ID) onDownload(s) }
    }

    private fun onDownload(s: DlState) {
        val context = app ?: return
        val m = current ?: return
        when (s) {
            is DlState.Done -> afterDownload(context, m)
            DlState.Mismatch -> if (Downloads.get(ITEM_ID)?.item?.makes != null) scheduler.execute { wholeInstead(context, m) }
            DlState.Ready, is DlState.Cancelled, is DlState.NoSpace -> {
                autoDownload = false
                if (flow.value is UpdateState.Downloading) { prefs(context).edit().remove(KEY_PENDING).apply(); set(context, UpdateState.Available(m)) }
            }
            else -> if (flow.value is UpdateState.Available) set(context, UpdateState.Downloading)
        }
    }

    /**
     * Fetches and verifies the channel manifest and settles [state]. Blocking; call it off the main thread. A [quiet]
     * check (one the owner did not ask for) leaves the state as it was when it fails, so no error appears unasked.
     */
    fun check(context: Context, quiet: Boolean = false) {
        app = context.applicationContext
        if (!UpdateLogic.enabled()) { set(context, UpdateState.Off); return }
        recoverOthers(context)
        val before = flow.value
        // An install that has gone quiet ends here, so the row's tap is never a dead end; otherwise the install is left to finish.
        if (before is UpdateState.Installing || before is UpdateState.NeedsConfirm) { recoverInstall(context); return }
        // A download that is fetching is left alone. One that stopped (paused, cut off, gave up) must not stop newer versions being seen.
        if (before == UpdateState.Checking || (before == UpdateState.Downloading && Downloads.get(ITEM_ID)?.active == true)) return
        set(context, UpdateState.Checking)
        try {
            val verdict = fetchVerdict(context)
            prefs(context).edit().putLong(KEY_LAST_CHECK, System.currentTimeMillis()).apply()
            settle(context, verdict, before)
        } catch (e: UpdateException) {
            Log.w(TAG, "check refused: ${context.resources.getResourceEntryName(e.words)} ${e.arg.orEmpty()}")
            set(context, if (quiet) before else failedCheck(before, context.getString(e.words, *listOfNotNull(e.arg).toTypedArray())))
        } catch (e: IOException) {
            Log.w(TAG, "check failed: ${e.javaClass.simpleName}")
            set(context, if (quiet) before else failedCheck(before, UpdateLogic.checkCause(context, e)))
        }
    }

    private fun failedCheck(before: UpdateState, reason: String): UpdateState =
        if (manifestOf(before) != null) before else UpdateState.Problem(ProblemKind.CheckFailed, reason = reason)

    private fun settle(context: Context, verdict: UpdateVerdict?, before: UpdateState) {
        when (verdict) {
            null -> set(context, if (before is UpdateState.Checking) UpdateState.Idle else before)
            UpdateVerdict.UpToDate -> {
                if (SecondaryPackage.entries.none { SecondaryUpdater.forPackage(it).offered }) dropSaved(context)
                current = null
                set(context, UpdateState.UpToDate)
            }
            is UpdateVerdict.Available -> offer(context, verdict.manifest)
            is UpdateVerdict.NeedsNewerAndroid -> set(context, UpdateState.NeedsNewerAndroid(verdict.minSdk, verdict.version))
            is UpdateVerdict.InstalledWithdrawn -> {
                val p = prefs(context)
                val code = installedCode(context)
                if (p.getLong(KEY_W_NOTICED, 0) != code) { p.edit().putLong(KEY_W_NOTICED, code).apply(); UpdateNotices.withdrawn(context, installedName(context)) }
                set(context, UpdateState.InstalledWithdrawn(installedName(context), verdict.fix))
            }
            is UpdateVerdict.Pulled -> {
                dropSaved(context)
                Downloads.get(ITEM_ID)?.discard()
                File(Downloads.dirOf(context), APK_NAME).delete()
                prefs(context).edit().remove(KEY_OFFERED).remove(KEY_PENDING).apply()
                UpdateNotices.clear(context)
                current = null
                set(context, UpdateState.Pulled(verdict.version))
            }
        }
    }

    private fun offer(context: Context, m: ChannelManifest) {
        current = m
        val p = prefs(context)
        p.edit().putLong(KEY_OFFERED, m.versionCode).apply()
        val state = if (readyApk(context, m)) UpdateState.Downloaded(m) else UpdateState.Available(m)
        set(context, state)
        if (!autoStart(context, m, state)) notifyOffer(context, m)
    }

    /** One notice when a version is found, at most one a day, then a reminder after a week (an urgent version, each day). */
    private fun notifyOffer(context: Context, m: ChannelManifest) {
        val p = prefs(context)
        val same = p.getLong(KEY_N_CODE, 0) == m.versionCode
        val first = if (same) p.getLong(KEY_N_FIRST, 0) else 0
        val last = if (same) p.getLong(KEY_N_LAST, 0) else 0
        val now = System.currentTimeMillis()
        val kind = UpdateNotices.due(first, last, now, m.urgent, p.getLong(KEY_N_LAST, 0)) ?: return
        UpdateNotices.found(context, m, kind)
        p.edit().putLong(KEY_N_CODE, m.versionCode).putLong(KEY_N_FIRST, if (first > 0) first else now).putLong(KEY_N_LAST, now).apply()
    }

    /** The patch from the installed build when the manifest names one and none has failed for this version, else the whole APK. */
    internal fun itemOf(m: ChannelManifest): Item {
        val patch = app?.let { c ->
            if (prefs(c).getLong(KEY_PATCH_FAILED, 0) == m.versionCode) null else UpdateLogic.patchFor(m.patches, installedCode(c), m.size)
        }
        val name = "AgentHQ ${m.version}"
        if (patch == null) return Item(ITEM_ID, name, m.url, m.size, m.sha256, DataPurpose.AppUpdates, m.size, APK_NAME)
        val makes = Rebuilt(app!!.packageName, APK_NAME, m.size, m.sha256)
        return Item(ITEM_ID, name, patch.url, patch.size, patch.sha256, DataPurpose.AppUpdates, m.size * 2, "$APK_NAME.patch", makes = makes)
    }

    /** What getting [m] costs, for the screens and notices that say it. */
    fun downloadSize(m: ChannelManifest): Long = itemOf(m).size

    /** A patch that did not come out right: the whole APK is fetched instead, asked for as the patch was. */
    private fun wholeInstead(context: Context, m: ChannelManifest) {
        prefs(context).edit().putLong(KEY_PATCH_FAILED, m.versionCode).apply()
        val download = Downloads.engine(context, itemOf(m))
        set(context, UpdateState.Downloading)
        if (autoDownload) download.requestByItself() else download.request()
    }

    /**
     * The owner chose Download and install. The file comes over the download engine (which may ask about mobile data); when it is
     * checked, HQ must be free (the idle gate) before Android's installer gets it. Blocking only for the gate; call it off the main thread.
     */
    fun install(context: Context, manifest: ChannelManifest, stopAndInstall: Boolean = false) {
        app = context.applicationContext
        current = manifest
        forceStop = stopAndInstall
        autoDownload = false
        listenToDownloads()
        val p = prefs(context)
        p.edit().putLong(KEY_PENDING, manifest.versionCode).apply()
        if (!canInstall(context)) { set(context, UpdateState.Problem(ProblemKind.NotAllowed, manifest)); return }
        if (manifest.size <= 0) { set(context, UpdateState.Problem(ProblemKind.CheckFailed, manifest)); return }
        if (readyApk(context, manifest)) { afterDownload(context, manifest); return }
        set(context, UpdateState.Downloading)
        Downloads.engine(context, itemOf(manifest)).request()
    }

    /** The checked file is here: the install goes on at once while the app is in front, otherwise a notice carries it. */
    private fun afterDownload(context: Context, m: ChannelManifest) {
        set(context, UpdateState.Downloaded(m))
        if (autoDownload) { autoDownload = false; scheduleAuto(context, 0); return }
        // With the owner away it says so, and goes on by itself where automatic installs are on.
        if (!AppVisibility.visible && !forceStop) { UpdateNotices.downloaded(context, m); scheduleAuto(context, 0); return }
        gateThenCommit(context, m)
    }

    /** The idle gate: nothing of HQ's is running (no chat turn, backup, outbox send or other download), or the owner chose to stop it. */
    private fun gateThenCommit(context: Context, m: ChannelManifest) {
        if (!forceStop) {
            val reason = busyNow(context)
            if (reason != null) { set(context, UpdateState.Busy(m, reason)); return }
        }
        forceStop = false
        val apk = File(Downloads.dirOf(context), APK_NAME)
        if (!fileMatches(apk, m)) {
            apk.delete()
            Downloads.get(ITEM_ID)?.discard()
            set(context, UpdateState.Problem(ProblemKind.NotInstalled, m))
            return
        }
        // One session at a time: an earlier one that never answered is put away first, so Android never holds two confirm screens.
        if (prefs(context).getInt(KEY_SESSION, NO_SESSION) != NO_SESSION) clearInstall(context, abandon = true)
        try {
            // The state is written before Android is told to commit, so its answer (which can come at once, on another thread) never meets an older state.
            commit(context, apk) { id ->
                val now = System.currentTimeMillis()
                prefs(context).edit().putLong(KEY_INSTALLING, m.versionCode).putString(KEY_INSTALLING_NAME, m.version).putLong(KEY_OPEN_AT, if (AppVisibility.visible) now else 0L)
                    .putInt(KEY_SESSION, id).putLong(KEY_INSTALL_AT, now).remove(KEY_PENDING).apply()
                confirmIntent = null
                UpdateNotices.clear(context)
                set(context, UpdateState.Installing)
                watchInstall(context, UpdateLogic.INSTALL_QUIET_MS)
            }
        } catch (e: IOException) {
            Log.w(TAG, "install failed: ${e.javaClass.simpleName}")
            clearInstall(context, abandon = false)
            set(context, UpdateState.Problem(ProblemKind.NotInstalled, m))
        } catch (e: SecurityException) {
            Log.w(TAG, "install refused: ${e.javaClass.simpleName}")
            clearInstall(context, abandon = false)
            set(context, UpdateState.Problem(ProblemKind.NotAllowed, m))
        } catch (e: RuntimeException) {
            // Android's installer can also refuse with an illegal-state error; the state must not stay "installing" over it.
            Log.w(TAG, "install stopped: ${e.javaClass.simpleName}")
            clearInstall(context, abandon = false)
            set(context, UpdateState.Problem(ProblemKind.NotInstalled, m))
        }
    }

    /** True when Android's answer is about the session this run is waiting on; an answer about one already put away is ignored. */
    internal fun sessionIsCurrent(context: Context, id: Int): Boolean = id < 0 || prefs(context).getInt(KEY_SESSION, NO_SESSION) == id

    /** Forgets the install in flight and, when asked, tells Android to drop its session so no confirm screen is left waiting for a tap nobody will see. */
    private fun clearInstall(context: Context, abandon: Boolean) {
        val p = prefs(context)
        val id = p.getInt(KEY_SESSION, NO_SESSION)
        // The record goes first: abandoning makes Android answer "aborted", and that answer must find nothing it matches.
        p.edit().remove(KEY_SESSION).remove(KEY_INSTALL_AT).remove(KEY_INSTALLING).remove(KEY_INSTALLING_NAME).remove(KEY_OPEN_AT).apply()
        confirmIntent = null
        installTask?.cancel(false)
        if (abandon && id != NO_SESSION) try { context.packageManager.packageInstaller.abandonSession(id) } catch (e: Exception) { Log.w(TAG, "abandon refused: ${e.javaClass.simpleName}") }
    }

    private fun sessionAlive(context: Context): Boolean {
        val id = prefs(context).getInt(KEY_SESSION, NO_SESSION)
        return id != NO_SESSION && try { context.packageManager.packageInstaller.getSessionInfo(id) != null } catch (e: Exception) { false }
    }

    private fun watchInstall(context: Context, afterMs: Long) {
        val c = context.applicationContext
        installTask?.cancel(false)
        installTask = scheduler.schedule(Runnable {
            try { recoverInstall(c) } catch (e: Exception) { Log.w(TAG, "install watch stopped: ${e.javaClass.simpleName}") }
        }, afterMs + 1_000, TimeUnit.MILLISECONDS)
    }

    /**
     * An install that is neither asking nor answering must not hold the screen forever. Once it has waited long enough (the timer, coming
     * back to the app, opening the Update page and a check all ask), the session is put away: a plain install is shown as one that did not
     * finish, with the update one tap away, and a confirm nobody tapped goes back to "downloaded". Safe to call at any time.
     */
    fun recoverInstall(context: Context) {
        app = context.applicationContext
        val s = flow.value
        if (s !is UpdateState.Installing && s !is UpdateState.NeedsConfirm) return
        val p = prefs(context)
        val needsConfirm = s is UpdateState.NeedsConfirm
        if (!UpdateLogic.installQuiet(p.getLong(KEY_INSTALL_AT, 0), System.currentTimeMillis(), needsConfirm)) return
        val m = manifestOf(s) ?: current
        clearInstall(context, abandon = true)
        set(context, when {
            m == null -> UpdateState.Idle
            needsConfirm -> UpdateState.Downloaded(m)
            else -> UpdateState.Problem(ProblemKind.NoAnswer, m)
        })
    }

    /**
     * Android's installer needs the owner's OK. With the app in front its screen opens at once; either way the state says so (a row, a line
     * and a button, not a silent wait) and a notice carries it when the app is away. [confirm] shows the screen again.
     */
    internal fun confirmPending(context: Context, screen: Intent?) {
        app = context.applicationContext
        confirmIntent = screen
        prefs(context).edit().putLong(KEY_INSTALL_AT, System.currentTimeMillis()).apply()
        val m = current
        if (m != null) set(context, UpdateState.NeedsConfirm(m))
        watchInstall(context, UpdateLogic.CONFIRM_WAIT_MS)
        if (AppVisibility.visible && showConfirm(context)) return
        UpdateNotices.confirmNeeded(context, m?.version ?: prefs(context).getString(KEY_INSTALLING_NAME, null).orEmpty())
    }

    /** Opens Android's confirm screen; false when there is none to open or Android would not start it. */
    private fun showConfirm(context: Context): Boolean {
        val screen = confirmIntent ?: return false
        return try {
            context.startActivity(Intent(screen).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            true
        } catch (e: Exception) {
            Log.w(TAG, "confirm screen would not open: ${e.javaClass.simpleName}")
            false
        }
    }

    /**
     * The owner's one tap on "Confirm install". The saved confirm screen opens again when Android still holds its session; when the session
     * is gone (the process restarted, or Android dropped it) the install starts afresh, with the owner here to answer it.
     */
    fun confirm(context: Context) {
        app = context.applicationContext
        val m = (flow.value as? UpdateState.NeedsConfirm)?.manifest ?: return
        if (sessionAlive(context) && showConfirm(context)) return
        clearInstall(context, abandon = true)
        install(context, m)
    }

    /** A session saved by an earlier run that never heard Android's answer: put away, so nothing waits for a tap nobody will see. */
    private fun dropStaleSession(context: Context) {
        val p = prefs(context)
        if (p.getInt(KEY_SESSION, NO_SESSION) == NO_SESSION) return
        if (!UpdateLogic.sessionStale(p.getLong(KEY_INSTALL_AT, 0), System.currentTimeMillis())) return
        clearInstall(context, abandon = true)
    }

    private fun readyApk(context: Context, m: ChannelManifest): Boolean = m.size > 0 && File(Downloads.dirOf(context), APK_NAME).let { it.exists() && it.length() == m.size }

    private fun fileMatches(apk: File, m: ChannelManifest): Boolean {
        if (!apk.exists() || apk.length() != m.size) return false
        val digest = MessageDigest.getInstance("SHA-256")
        apk.inputStream().use { input ->
            val buffer = ByteArray(BUFFER_BYTES)
            while (true) { val n = input.read(buffer); if (n < 0) break; digest.update(buffer, 0, n) }
        }
        return digest.digest().joinToString("") { "%02x".format(it) } == m.sha256
    }

    /**
     * The owner chose "Wait until it's done": polls until HQ is free, then installs; [cancelWait] ends it ("Not now").
     * Blocking, so call it off the main thread.
     */
    fun waitThenInstall(context: Context, manifest: ChannelManifest) {
        waiting = true
        try {
            while (waiting) {
                val busy = busyStatus(context)
                val reason = busyNow(context, busy)
                if (reason == null) break
                set(context, UpdateState.Waiting(manifest, busy?.chatTurns ?: 0))
                try { Thread.sleep(UpdateLogic.BUSY_POLL_MS) } catch (_: InterruptedException) { waiting = false }
            }
            if (waiting) install(context, manifest, stopAndInstall = true) else set(context, UpdateState.Available(manifest))
        } finally {
            waiting = false
        }
    }

    fun cancelWait() { waiting = false }

    /** "Not now" on the busy dialog: the update stays offered, and the checked file stays too. */
    fun dismissBusy(manifest: ChannelManifest) {
        if (flow.value is UpdateState.Busy) set(app, if (readyApk(app ?: return, manifest)) UpdateState.Downloaded(manifest) else UpdateState.Available(manifest))
    }

    @Volatile private var waiting = false

    /** Why an install would stop work right now, or null. HQ not answering counts as free: there is nothing of its to stop. */
    fun busyNow(context: Context, status: BusyStatus? = busyStatus(context)): BusyReason? =
        UpdateLogic.busyReason(status, outboxWaiting(context), VoiceEngines.downloading() || otherDownload())

    private fun otherDownload(): Boolean = Downloads.states.value.any { (id, s) -> id != ITEM_ID && s is DlState.Downloading }

    private fun outboxWaiting(context: Context): Boolean = example.hq.spike.safe.NotesCopy.waitingCount(context.filesDir) > 0

    private fun busyStatus(context: Context): BusyStatus? = try {
        val token = HubService.token(context)
        val request = Request.Builder().url("http://127.0.0.1:$BUSY_PORT${UpdateLogic.BUSY_PATH}").header("Authorization", "******").build()
        http.newBuilder().connectTimeout(2, TimeUnit.SECONDS).readTimeout(3, TimeUnit.SECONDS).build().newCall(request).execute().use { r ->
            if (r.isSuccessful) UpdateLogic.parseBusy(r.body.string()) else null
        }
    } catch (_: IOException) {
        null
    }

    /** What Android's installer answered, from [InstallResultReceiver]. Success needs no state: the app is replaced. */
    internal fun finished(context: Context, status: Int, message: String?, session: Int) {
        app = context.applicationContext
        if (!sessionIsCurrent(context, session)) return
        val kind = UpdateLogic.problemOf(status, message) ?: return
        val m = current ?: manifestOf(flow.value)
        Log.w(TAG, "Android refused the install, status $status: $message")
        clearInstall(context, abandon = false)
        set(context, UpdateState.Problem(kind, m, UpdateLogic.reasonOf(status, message)))
    }

    /** The first thing after a restart: an install that went through is told once, and what it left behind is removed. */
    private fun settleInstalled(context: Context) {
        val p = prefs(context)
        val code = p.getLong(KEY_INSTALLING, 0)
        if (code <= 0 || installedCode(context) < code) return
        val name = p.getString(KEY_INSTALLING_NAME, null) ?: installedName(context)
        // Only an install that began with the owner in the app, and not long ago, gets the pop-up: a stale stamp never pulls them up later.
        val wasOpen = UpdateLogic.reopenDue(p.getLong(KEY_OPEN_AT, 0), System.currentTimeMillis())
        p.edit().remove(KEY_INSTALLING).remove(KEY_INSTALLING_NAME).remove(KEY_OPEN_AT).remove(KEY_SESSION).remove(KEY_INSTALL_AT).remove(KEY_PENDING).putLong(KEY_INSTALLED_AT, System.currentTimeMillis()).putString(KEY_INSTALLED_NAME, name).apply()
        dropSaved(context)
        File(Downloads.dirOf(context), APK_NAME).delete()
        UpdateNotices.installed(context, name, comeBack = wasOpen)
        lineFlow.value = Line(R.string.upd_updated_snack, name)
    }

    /** A checked manifest saved on disk, signed again, offers its update without the network. */
    private fun reloadSaved(context: Context) {
        val dir = savedDir(context)
        val manifestFile = File(dir, UpdateLogic.CHANNEL_FILE)
        val sigFile = File(dir, UpdateLogic.CHANNEL_FILE + ".minisig")
        if (!manifestFile.exists() || !sigFile.exists()) return
        if (!signatureHolds(context, manifestFile, sigFile)) { dropSaved(context); return }
        val manifest = UpdateLogic.parse(manifestFile.readText()) ?: run { dropSaved(context); return }
        val others = considerOthers(context, manifest, channel(context) == UpdateChannel.Main)
        val verdict = UpdateLogic.verdict(manifest, installedCode(context), Build.VERSION.SDK_INT, bucket(context), channel(context) == UpdateChannel.Main, true)
        when (verdict) {
            is UpdateVerdict.Available -> { current = verdict.manifest; set(context, if (readyApk(context, manifest)) UpdateState.Downloaded(manifest) else UpdateState.Available(manifest)) }
            is UpdateVerdict.NeedsNewerAndroid -> set(context, UpdateState.NeedsNewerAndroid(verdict.minSdk, verdict.version))
            is UpdateVerdict.InstalledWithdrawn -> set(context, UpdateState.InstalledWithdrawn(installedName(context), verdict.fix))
            else -> if (!others) dropSaved(context)
        }
        val download = Downloads.get(ITEM_ID)
        if (download != null && current != null && flow.value is UpdateState.Available) onDownload(download.state.value)
    }

    private fun savedDir(context: Context) = File(context.noBackupFilesDir, DIR).apply { mkdirs() }

    private fun dropSaved(context: Context) {
        File(savedDir(context), UpdateLogic.CHANNEL_FILE).delete()
        File(savedDir(context), UpdateLogic.CHANNEL_FILE + ".minisig").delete()
    }

    /** The keyboard, launcher and engine end their own quiet installs, asked at the same moments as the app's. */
    private fun recoverOthers(context: Context) = SecondaryPackage.entries.forEach { SecondaryUpdater.forPackage(it).recover(context) }

    /** The Update page opened: the dot goes, an old check is renewed, and a checked file waiting for its install goes on. */
    fun pageOpened(context: Context) {
        app = context.applicationContext
        recoverInstall(context)
        recoverOthers(context)
        val m = manifestOf(flow.value) ?: current
        if (m != null) prefs(context).edit().putLong(KEY_OPENED, m.versionCode).apply()
        refreshDot()
        // A checked file is not installed just because the page opened: the install closes HQ, so the owner taps it (after being told).
        if (System.currentTimeMillis() - prefs(context).getLong(KEY_LAST_CHECK, 0) > PAGE_CHECK_MS) check(context)
    }

    /** "Not now": the dot and the card stay away for seven days, or until a newer version. */
    fun notNow(context: Context) {
        val m = manifestOf(flow.value) ?: current ?: return
        prefs(context).edit().putLong(KEY_SNOOZE_CODE, m.versionCode).putLong(KEY_SNOOZE_UNTIL, System.currentTimeMillis() + SNOOZE_MS).apply()
        refreshDot()
    }

    /**
     * Coming back to the app: an install permission given in Android's settings starts the saved download by itself.
     * Otherwise an old answer is renewed quietly, so a new version shows on the line under the bar without opening Settings.
     */
    fun onForeground(context: Context) {
        app = context.applicationContext
        recoverInstall(context)
        recoverOthers(context)
        val s = flow.value
        val m = (s as? UpdateState.Problem)?.takeIf { it.kind == ProblemKind.NotAllowed }?.manifest
        if (m != null && prefs(context).getLong(KEY_PENDING, 0) == m.versionCode && canInstall(context)) {
            lineFlow.value = Line(R.string.upd_back_allowed)
            install(context, m)
            return
        }
        if (UpdateLogic.enabled() && UpdateLogic.foregroundDue(prefs(context).getLong(KEY_LAST_CHECK, 0), System.currentTimeMillis())) check(context, quiet = true)
    }

    fun facts(context: Context): Facts {
        val p = prefs(context)
        val at = p.getLong(KEY_INSTALLED_AT, 0)
        val today = if (at > 0 && java.time.LocalDate.now() == java.time.Instant.ofEpochMilli(at).atZone(java.time.ZoneId.systemDefault()).toLocalDate()) p.getString(KEY_INSTALLED_NAME, null) else null
        return Facts(installedName(context), installedCode(context), Build.VERSION.RELEASE.orEmpty(), p.getLong(KEY_LAST_CHECK, 0), today, canInstall(context))
    }

    fun manifestOf(s: UpdateState): ChannelManifest? = when (s) {
        is UpdateState.Available -> s.manifest
        is UpdateState.Downloaded -> s.manifest
        is UpdateState.Busy -> s.manifest
        is UpdateState.Waiting -> s.manifest
        is UpdateState.NeedsConfirm -> s.manifest
        is UpdateState.Problem -> s.manifest
        UpdateState.Downloading, UpdateState.Installing -> current
        else -> null
    }

    private fun set(context: Context?, s: UpdateState) {
        if (context != null) app = context.applicationContext
        flow.value = s
        refreshDot()
    }

    private fun refreshDot() {
        val context = app ?: return
        val m = manifestOf(flow.value)
        val p = prefs(context)
        val now = System.currentTimeMillis()
        val snoozed = m != null && p.getLong(KEY_SNOOZE_CODE, 0) == m.versionCode && now < p.getLong(KEY_SNOOZE_UNTIL, 0)
        hiddenFlow.value = snoozed
        dotFlow.value = m != null && !snoozed && p.getLong(KEY_OPENED, 0) != m.versionCode && flow.value !is UpdateState.Installing
    }

    private fun canInstall(context: Context): Boolean = context.packageManager.canRequestPackageInstalls()

    private fun installedName(context: Context): String =
        context.packageManager.getPackageInfo(context.packageName, 0).versionName.orEmpty().ifBlank { installedCode(context).toString() }

    /** The percent bucket this phone is in for staged rollouts: drawn once, kept. */
    private fun bucket(context: Context): Int {
        val p = prefs(context)
        if (!p.contains(KEY_BUCKET)) p.edit().putInt(KEY_BUCKET, java.util.concurrent.ThreadLocalRandom.current().nextInt(BUCKETS)).apply()
        return p.getInt(KEY_BUCKET, 0)
    }

    /** Null when the manifest is older than one already seen: the state stays as it was. A good one is saved, with its signature, for the next start. */
    private fun fetchVerdict(context: Context): UpdateVerdict? {
        val selectedChannel = channel(context)
        val url = UpdateLogic.manifestUrl(selectedChannel)
        val staging = File(savedDir(context), "staging").apply { deleteRecursively(); mkdirs() }
        // The signature names the file it signed, so the manifest is saved under its release name.
        val manifestFile = File(staging, UpdateLogic.CHANNEL_FILE)
        val sigFile = File(staging, UpdateLogic.CHANNEL_FILE + ".minisig")
        try {
            manifestFile.writeBytes(UpdateLogic.retrying { getCapped(context, url) })
            sigFile.writeBytes(UpdateLogic.retrying { getCapped(context, "$url.minisig") })
            when (checkSignature(context, manifestFile, sigFile)) {
                true -> Unit
                false -> throw UpdateException(R.string.upd_c_signature)
                null -> throw UpdateException(R.string.upd_c_no_check)
            }
            val manifest = UpdateLogic.parse(manifestFile.readText()) ?: throw UpdateException(R.string.upd_c_form)
            return acceptManifest(context, selectedChannel, manifest, manifestFile, sigFile)
        } finally {
            staging.deleteRecursively()
        }
    }

    @Synchronized
    private fun acceptManifest(context: Context, selectedChannel: UpdateChannel, manifest: ChannelManifest, manifestFile: File, sigFile: File): UpdateVerdict? {
        val p = prefs(context)
        if (selectedChannel != channel(context) || !UpdateLogic.seqOk(manifest, p.getLong(KEY_SEQ, 0))) return null
        val bucket = bucket(context)
        val ignoreRollout = selectedChannel == UpdateChannel.Main
        val others = considerOthers(context, manifest, ignoreRollout)
        p.edit().putBoolean(KEY_AUTO_SIGNED, manifest.switches.autoInstall).putLong(KEY_SEQ, manifest.seq).putBoolean(KEY_SAVE_COPY, manifest.switches.saveCopy).putBoolean(KEY_START_COVER, manifest.switches.startCoverRemoval)
            .putBoolean(KEY_LOCK_ASSIST, manifest.switches.lockScreenAssistant).putStringSet(KEY_LOCK_OFF_MODELS, manifest.switches.lockScreenAssistOffModels.toSet()).apply()
        val offered = p.getLong(KEY_OFFERED, 0) == manifest.versionCode
        val verdict = UpdateLogic.verdict(manifest, installedCode(context), Build.VERSION.SDK_INT, bucket, ignoreRollout, offered)
        // Kept too when only another package is offered, so that offer survives a restart of the app.
        if (others || verdict is UpdateVerdict.Available || verdict is UpdateVerdict.NeedsNewerAndroid || verdict is UpdateVerdict.InstalledWithdrawn) {
            val dir = savedDir(context)
            manifestFile.copyTo(File(dir, UpdateLogic.CHANNEL_FILE), overwrite = true)
            sigFile.copyTo(File(dir, UpdateLogic.CHANNEL_FILE + ".minisig"), overwrite = true)
        }
        return verdict
    }

    /** Offers the keyboard, launcher and engine from a verified manifest; true when any of them has something newer. */
    private fun considerOthers(context: Context, manifest: ChannelManifest, ignoreRollout: Boolean): Boolean {
        val engine = manifest.secondary[SecondaryPackage.Engine]
        HqBinary.remember(context, engine?.versionCode, engine?.minApp ?: 0, manifest.withdrawn)
        val bucket = bucket(context)
        for (pkg in SecondaryPackage.entries) {
            SecondaryUpdater.forPackage(pkg).consider(context, manifest, Build.VERSION.SDK_INT, bucket, ignoreRollout)
        }
        return SecondaryPackage.entries.any { SecondaryUpdater.forPackage(it).offered }
    }

    private fun installedCode(context: Context): Long {
        val info = context.packageManager.getPackageInfo(context.packageName, 0)
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) info.longVersionCode else @Suppress("DEPRECATION") info.versionCode.toLong()
    }

    private fun getCapped(context: Context, url: String): ByteArray {
        http.newCall(Request.Builder().url(url).build()).execute().use { response ->
            if (!response.isSuccessful) throw UpdateException(R.string.upd_c_server, response.code.toString())
            val source = response.body.source()
            if (source.request(UpdateLogic.MANIFEST_MAX_BYTES + 1)) throw UpdateException(R.string.upd_c_large)
            return source.readByteArray().also { example.hq.spike.measure.Counters.get(context).addBytes(DataPurpose.AppUpdates, example.hq.spike.measure.Counters.metered(context), it.size.toLong()) }
        }
    }

    /** True only when `hq update verify-file` exits 0; any other result, including a missing binary, is a refusal. */
    private fun signatureHolds(context: Context, manifest: File, sig: File): Boolean = checkSignature(context, manifest, sig) == true

    /** True for a good signature, false for a refused one, null when the check itself did not run to its end. */
    private fun checkSignature(context: Context, manifest: File, sig: File): Boolean? = try {
        val lib = File(context.applicationInfo.nativeLibraryDir, "libhq.so")
        val pb = ProcessBuilder(lib.path, "update", "verify-file", manifest.path, sig.path).redirectErrorStream(true)
        // Nothing from the app's environment: the check reads two files and the key compiled into the binary.
        pb.environment().apply {
            clear()
            put("HOME", File(context.filesDir, "hqhome").apply { mkdirs() }.path)
            put("TMPDIR", context.cacheDir.path)
            System.getenv("ANDROID_ROOT")?.let { put("ANDROID_ROOT", it) }
            System.getenv("ANDROID_DATA")?.let { put("ANDROID_DATA", it) }
        }
        val child = pb.start()
        child.outputStream.close()
        if (!child.waitFor(VERIFY_WAIT_SECONDS, TimeUnit.SECONDS)) {
            child.destroyForcibly()
            null
        } else {
            child.exitValue() == 0
        }
    } catch (e: IOException) {
        Log.w(TAG, "verify-file could not run: ${e.javaClass.simpleName}")
        null
    }

    /** [beforeCommit] gets the session id and runs just before Android is handed the file, so the saved state is ready when its answer arrives. */
    private fun commit(context: Context, apk: File, beforeCommit: (Int) -> Unit) {
        val installer = context.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
        params.setSize(apk.length())
        params.setAppPackageName(context.packageName)
        // Android 12 and newer: an app updating itself needs no confirm screen, so an install that starts while the owner is away ends
        // without anything to tap. Where Android does not allow it (a build too soon after the last, or an older Android) it asks as before.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        val id = installer.createSession(params)
        try {
            installer.openSession(id).use { session ->
                apk.inputStream().use { input -> session.openWrite(APK_NAME, 0, apk.length()).use { out -> input.copyTo(out, BUFFER_BYTES); session.fsync(out) } }
                val result = Intent(ACTION_RESULT).setClass(context, InstallResultReceiver::class.java).setPackage(context.packageName)
                // Mutable because the installer adds its status to the intent.
                val pending = PendingIntent.getBroadcast(context, REQUEST_CODE, result, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE)
                beforeCommit(id)
                session.commit(pending.intentSender)
            }
        } catch (e: Exception) {
            // A session that never committed would sit in Android's list for days.
            try { installer.abandonSession(id) } catch (_: Exception) {}
            throw e
        }
    }

    /** The owner's switch: a checked update installs by itself while the app is away. On until the owner turns it off. */
    fun autoOn(context: Context): Boolean = prefs(context).getBoolean(KEY_AUTO, true)

    fun setAuto(context: Context, on: Boolean) {
        prefs(context).edit().putBoolean(KEY_AUTO, on).apply()
        if (on && flow.value is UpdateState.Downloaded) scheduleAuto(context, UpdateLogic.AUTO_AWAY_MS)
    }

    /** The screen left sight: a checked update installs by itself once the app has been away long enough. */
    fun leftApp(context: Context) {
        app = context.applicationContext
        if (flow.value is UpdateState.Downloaded) scheduleAuto(context, UpdateLogic.AUTO_AWAY_MS)
    }

    private fun snoozed(context: Context, m: ChannelManifest): Boolean {
        val p = prefs(context)
        return p.getLong(KEY_SNOOZE_CODE, 0) == m.versionCode && System.currentTimeMillis() < p.getLong(KEY_SNOOZE_UNTIL, 0)
    }

    /** The owner's switch and the signed one as last seen; the keyboard, launcher and engine follow the same two. */
    internal fun autoAllowedNow(context: Context): Boolean = UpdateLogic.enabled() && autoOn(context) && prefs(context).getBoolean(KEY_AUTO_SIGNED, true)

    private fun autoAllowed(context: Context, m: ChannelManifest): Boolean = UpdateLogic.enabled() && m.switches.autoInstall && autoOn(context) && !snoozed(context, m)

    /** True when the update will go on by itself (download unless roaming, install while away); false leaves the owner's notice to speak. */
    private fun autoStart(context: Context, m: ChannelManifest, state: UpdateState): Boolean {
        if (!autoAllowed(context, m) || !canInstall(context) || m.size <= 0) return false
        if (state is UpdateState.Downloaded) { scheduleAuto(context, 0); return true }
        val env = example.hq.spike.download.AndroidDownloadEnv(context)
        if (!UpdateLogic.autoDownloadOk(env.net(), env.askAnyNetwork())) return false
        autoDownload = true
        set(context, UpdateState.Downloading)
        Downloads.engine(context, itemOf(m)).requestByItself()
        return true
    }

    private fun scheduleAuto(context: Context, delayMs: Long) {
        val c = context.applicationContext
        autoTask?.cancel(false)
        autoTask = scheduler.schedule(Runnable {
            try { tryAuto(c) } catch (e: Exception) { Log.w(TAG, "auto install stopped: ${e.javaClass.simpleName}") }
        }, delayMs, TimeUnit.MILLISECONDS)
    }

    /**
     * Installs a checked update by itself when the app has been out of sight long enough and HQ has nothing running; otherwise
     * looks again when the wait is over. Never while the owner is in the app, and never one the owner put off with "Not now".
     */
    fun tryAuto(context: Context) {
        app = context.applicationContext
        if (!autoBusy.compareAndSet(false, true)) return
        try {
            val m = (flow.value as? UpdateState.Downloaded)?.manifest ?: return
            val p = prefs(context)
            val now = System.currentTimeMillis()
            val lastAt = p.getLong(KEY_AUTO_AT, 0)
            val wait = UpdateLogic.autoWait(autoAllowed(context, m), AppVisibility.visible, AppVisibility.hiddenSince, now, lastAt, m.urgent)
            if (wait != null) {
                val again = UpdateLogic.autoRetryIn(wait, AppVisibility.hiddenSince, now, lastAt)
                if (again > 0) scheduleAuto(context, again)
                return
            }
            if (!canInstall(context)) return
            if (busyNow(context) != null) { scheduleAuto(context, BUSY_RETRY_MS); return }
            current = m
            p.edit().putLong(KEY_AUTO_AT, now).apply()
            gateThenCommit(context, m)
        } finally {
            autoBusy.set(false)
        }
    }

    /** The signed manifest's `saveCopy` switch as last seen; on until a verified manifest says otherwise. */
    fun saveCopyAllowed(context: Context): Boolean = prefs(context).getBoolean(KEY_SAVE_COPY, true)

    /** False brings the old start cover back on every start; the signed switch is the way back if the status line alone proves too quiet. */
    fun startCoverRemoval(context: Context): Boolean = prefs(context).getBoolean(KEY_START_COVER, true)

    /** The signed lock-screen assistant switch for this phone model: off until a verified manifest turns it on, and off again for a model it lists. */
    fun lockScreenAssistAllowed(context: Context, model: String = Build.MODEL): Boolean =
        Switches(lockScreenAssistant = prefs(context).getBoolean(KEY_LOCK_ASSIST, false), lockScreenAssistOffModels = prefs(context).getStringSet(KEY_LOCK_OFF_MODELS, null).orEmpty().toList()).lockScreenAssistAllowed(model)

    private fun prefs(context: Context) = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    /** A check refused for a reason the owner is shown: the catalogue sentence [words], with [arg] in its one blank. */
    private class UpdateException(val words: Int, val arg: String? = null) : Exception()
}
