package example.hq.spike.update

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.os.Build
import android.os.PowerManager
import android.util.Log
import example.hq.spike.R
import example.hq.spike.download.DlState
import example.hq.spike.download.Downloads
import example.hq.spike.download.Item
import example.hq.spike.download.Rebuilt
import example.hq.spike.measure.DataPurpose
import java.io.File
import java.io.IOException
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update

/** The update state for one supported secondary package. */
sealed interface SecondaryState {
    data object None : SecondaryState
    data class Offered(val entry: SecondaryEntry) : SecondaryState
    data class Working(
        val entry: SecondaryEntry,
        val item: Item,
        val verifying: Boolean = false,
        val confirm: Intent? = null,
    ) : SecondaryState
    /** [reason] is Android's own word for a refusal, kept so it can be read back. */
    data class Failed(val kind: ProblemKind, val entry: SecondaryEntry, val reason: String? = null) : SecondaryState
}

/**
 * Downloads an upgrade, verifies the archive and hands it to Android's installer. The owner's tap starts it, or
 * [tryAuto] does when [UpdateLogic.secondaryAutoOk] says nobody would notice. No state here can last for ever: an
 * install Android never answers is ended by [recover], and a refused one keeps the checked file, so trying again
 * costs no data.
 */
class SecondaryUpdater private constructor(private val pkg: SecondaryPackage) {
    companion object {
        private const val TAG = "hq-secondary-update"
        private const val HOME_REQUEST_CODE = 7002
        private const val KEYS_REQUEST_CODE = 7003
        private const val ENGINE_REQUEST_CODE = 7004
        private const val KEY_ENGINE_AUTO_AT = "engine_auto_at"
        private const val KEY_ENGINE_NOTICED = "engine_noticed"
        private const val RESTART_WAIT_MS = 10L * 60 * 1000
        private const val NO_SESSION = -1
        private const val BUFFER_BYTES = 64 * 1024

        private val updaters = SecondaryPackage.entries.associateWith(::SecondaryUpdater)
        private val scheduler = Executors.newSingleThreadScheduledExecutor { r -> Thread(r, TAG).apply { isDaemon = true } }

        fun forPackage(pkg: SecondaryPackage): SecondaryUpdater = updaters.getValue(pkg)
    }

    private val itemId = "update-${pkg.manifestKey}"
    private val sessionKey = "${pkg.manifestKey}_session"
    private val installAtKey = "${pkg.manifestKey}_install_at"
    private val requestCode = when (pkg) {
        SecondaryPackage.Home -> HOME_REQUEST_CODE
        SecondaryPackage.Keys -> KEYS_REQUEST_CODE
        SecondaryPackage.Engine -> ENGINE_REQUEST_CODE
    }
    /** True while the update in flight was started by itself: Android is told not to ask, and nothing is popped up. */
    @Volatile private var auto = false
    private val flow = MutableStateFlow<SecondaryState>(SecondaryState.None)
    val state: StateFlow<SecondaryState> = flow
    private val listening = java.util.concurrent.atomic.AtomicBoolean()
    private val policyLock = Any()
    private var authorized: SecondaryEntry? = null
    /** Starts the download; a test replaces it, since the real one asks Android about storage and the network. */
    internal var request: (Context, Item, Boolean) -> Unit = { context, item, byItself ->
        Downloads.engine(context, item).let { if (byItself) it.requestByItself() else it.request() }
    }

    /** Refresh the offer using an already verified channel manifest. */
    fun consider(context: Context, m: ChannelManifest, sdk: Int, bucket: Int, ignoreRollout: Boolean) {
        val entry = try {
            if (pkg == SecondaryPackage.Engine) {
                UpdateLogic.engineOffer(m, ownCode(context), installedCode(context), sdk, bucket, ignoreRollout)
            } else {
                UpdateLogic.secondaryOffer(m, pkg, installedCode(context), sdk, bucket, ignoreRollout)
            }
        } catch (e: RuntimeException) {
            Log.w(TAG, "package check stopped: ${e.javaClass.simpleName}")
            null
        }
        setOffer(entry)
        // The first install of the engine needs the owner's OK, so it is told once; later ones go on by themselves.
        if (pkg == SecondaryPackage.Engine && entry != null && installedCode(context) == null && prefs(context).getLong(KEY_ENGINE_NOTICED, 0) == 0L) {
            prefs(context).edit().putLong(KEY_ENGINE_NOTICED, entry.versionCode).apply()
            UpdateNotices.engineOffered(context)
        }
    }

    /** True while this package has a newer build to offer or is installing one. */
    val offered: Boolean get() = flow.value != SecondaryState.None

    /** Starts the offered update without a tap when the rules allow it. Blocking; call it off the main thread. */
    fun tryAuto(context: Context) {
        val app = context.applicationContext
        if (flow.value !is SecondaryState.Offered || !autoOk(app)) return
        if (pkg == SecondaryPackage.Engine) prefs(app).edit().putLong(KEY_ENGINE_AUTO_AT, System.currentTimeMillis()).apply()
        start(app, byItself = true)
    }

    private fun autoOk(context: Context): Boolean = UpdateLogic.secondaryAutoOk(
        pkg,
        allowed = Updater.autoAllowedNow(context),
        sdk = Build.VERSION.SDK_INT,
        installedByUs = installedByUs(context),
        networkOk = example.hq.spike.download.AndroidDownloadEnv(context).let { UpdateLogic.autoDownloadOk(it.net(), it.askAnyNetwork()) },
        visible = AppVisibility.visible,
        hiddenSince = AppVisibility.hiddenSince,
        screenOn = context.getSystemService(PowerManager::class.java)?.isInteractive != false,
        hubBusy = pkg == SecondaryPackage.Engine && Updater.busyNow(context) != null,
        lastAutoAt = prefs(context).getLong(KEY_ENGINE_AUTO_AT, 0),
        now = System.currentTimeMillis(),
    )

    /** Android lets an update go on without asking only for a package this app installed. */
    private fun installedByUs(context: Context): Boolean = Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && try {
        context.packageManager.getInstallSourceInfo(pkg.packageName).installingPackageName == context.packageName
    } catch (_: PackageManager.NameNotFoundException) {
        false
    }

    /** Invalidate offers from the previously selected update channel. */
    fun clearOffer() = setOffer(null)

    private fun setOffer(entry: SecondaryEntry?) = synchronized(policyLock) {
        authorized = entry
        flow.update { current ->
            // An install on its way is left to finish. A download that stopped (paused, cut off, gave up) makes way for a newer build.
            if (current is SecondaryState.Working && !(entry != current.entry && stalled(current))) current else offerState()
        }
    }

    private fun stalled(working: SecondaryState.Working): Boolean =
        !working.verifying && working.confirm == null && Downloads.get(itemId)?.active != true

    private fun offerState(): SecondaryState = authorized?.let { SecondaryState.Offered(it) } ?: SecondaryState.None

    private fun settle(entry: SecondaryEntry, problem: ProblemKind? = null, reason: String? = null) = synchronized(policyLock) {
        flow.value = if (authorized == entry && problem != null) SecondaryState.Failed(problem, entry, reason) else offerState()
    }

    /** Start the download in response to the owner's tap. Call off the main thread. */
    fun install(context: Context) = start(context, byItself = false)

    private fun start(context: Context, byItself: Boolean) {
        var current = flow.value
        // "Confirm install": the screen Android gave before may have been closed for good, so a new one is asked for.
        // The checked file is still here, so nothing is downloaded again.
        if (!byItself && current is SecondaryState.Working && current.confirm != null) {
            dropSession(context, abandon = true)
            synchronized(policyLock) { flow.value = offerState() }
            current = flow.value
        }
        val entry = when (current) {
            is SecondaryState.Offered -> current.entry
            is SecondaryState.Failed -> current.entry
            else -> return
        }
        val app = context.applicationContext
        val item = itemOf(app, entry)
        val working = SecondaryState.Working(entry, item)
        if (!flow.compareAndSet(current, working)) return
        auto = byItself
        try {
            if (!app.packageManager.canRequestPackageInstalls()) {
                settle(entry, ProblemKind.NotAllowed)
                return
            }
            // A session left by an earlier run of the app would otherwise turn the owner's tap into nothing.
            val id = prefs(app).getInt(sessionKey, NO_SESSION)
            if (id != NO_SESSION) {
                val alive = app.packageManager.packageInstaller.getSessionInfo(id) != null
                if (UpdateLogic.keepSavedSession(alive, byItself, prefs(app).getLong(installAtKey, 0), System.currentTimeMillis())) {
                    settle(entry)
                    return
                }
                dropSession(app, abandon = alive)
            }
            if (listening.compareAndSet(false, true)) {
                Downloads.listen { changed, state -> if (changed.id == itemId) onDownload(app, changed, state) }
            }
            // A file fetched earlier and not installed (refused, stopped, or the phone was in use) goes straight to the check.
            if (File(Downloads.dirOf(app), pkg.apkName).length() == entry.size && flow.compareAndSet(working, working.copy(verifying = true))) {
                Thread({ verifyThenCommit(app, entry, keptFile = true) }, TAG).start()
                return
            }
            request(app, item, byItself)
        } catch (e: RuntimeException) {
            Log.w(TAG, "download request stopped: ${e.javaClass.simpleName}")
            settle(entry, ProblemKind.NotInstalled)
        }
    }

    private val patchFailedKey = "${pkg.manifestKey}_patch_failed"

    /** As [Updater.itemOf]: a patch from the installed package where there is one, else the whole APK. */
    private fun itemOf(app: Context, entry: SecondaryEntry): Item {
        val patch = if (prefs(app).getLong(patchFailedKey, 0) == entry.versionCode) null else UpdateLogic.patchFor(entry.patches, installedCode(app), entry.size)
        val name = app.getString(label)
        if (patch == null) return Item(itemId, name, entry.url, entry.size, entry.sha256, DataPurpose.AppUpdates, entry.size, pkg.apkName)
        val makes = Rebuilt(pkg.packageName, pkg.apkName, entry.size, entry.sha256)
        return Item(itemId, name, patch.url, patch.size, patch.sha256, DataPurpose.AppUpdates, entry.size * 2, "${pkg.apkName}.patch", makes = makes)
    }

    private val label: Int get() = when (pkg) {
        SecondaryPackage.Home -> R.string.home_upd_title
        SecondaryPackage.Keys -> R.string.keys_upd_title
        SecondaryPackage.Engine -> R.string.engine_upd_title
    }

    private fun onDownload(app: Context, item: Item, state: DlState) {
        val working = (flow.value as? SecondaryState.Working)?.takeIf { !it.verifying && it.item == item } ?: return
        when (state) {
            is DlState.Done -> if (flow.compareAndSet(working, working.copy(verifying = true))) {
                Thread({ verifyThenCommit(app, working.entry) }, TAG).start()
            } else Unit
            is DlState.Cancelled -> settle(working.entry)
            // One that started by itself goes back to the offer, to be tried again within the hour; the owner's keeps its Try again.
            is DlState.ServerFailing -> if (auto) settle(working.entry) else Unit
            // A patch that did not come out right is followed by the whole APK; a whole APK that did not is a fault.
            is DlState.Mismatch -> if (item.makes == null) settle(working.entry, ProblemKind.NotVerified) else scheduler.execute {
                prefs(app).edit().putLong(patchFailedKey, working.entry.versionCode).apply()
                settle(working.entry)
                start(app, auto)
            }
            else -> Unit
        }
    }

    private fun verifyThenCommit(app: Context, entry: SecondaryEntry, keptFile: Boolean = false) {
        val apk = File(Downloads.dirOf(app), pkg.apkName)
        try {
            if (!verified(app, apk, entry)) {
                discard(apk)
                // A kept file can belong to an older offer of the same size: fetch this one instead of reporting it.
                if (keptFile) refetch(app, entry) else settle(entry, ProblemKind.NotVerified)
                return
            }
            val installed = installedCode(app)
            val older = if (installed == null) pkg == SecondaryPackage.Engine else installed < entry.versionCode
            if (!older) {
                discard(apk)
                retire(entry)
                return
            }
            // The download can take a while: an update that started by itself looks again before it replaces anything.
            if (auto && !autoOk(app)) {
                settle(entry)
                return
            }
            if (!commit(app, apk, entry)) {
                discard(apk)
                settle(entry)
            } else {
                watch(app, UpdateLogic.INSTALL_QUIET_MS)
            }
        } catch (e: IOException) {
            fail(app, apk, e, ProblemKind.NotInstalled, entry)
        } catch (e: SecurityException) {
            fail(app, apk, e, ProblemKind.NotAllowed, entry)
        } catch (e: RuntimeException) {
            fail(app, apk, e, ProblemKind.NotInstalled, entry)
        }
    }

    private fun refetch(app: Context, entry: SecondaryEntry) {
        val checking = flow.value as? SecondaryState.Working ?: return
        val downloading = checking.copy(verifying = false)
        if (flow.compareAndSet(checking, downloading)) request(app, downloading.item, auto) else settle(entry)
    }

    private fun verified(app: Context, apk: File, entry: SecondaryEntry): Boolean {
        if (!apk.isFile || apk.length() != entry.size) return false
        val hash = UpdateLogic.sha256Of(apk)
        val info = app.packageManager.getPackageArchiveInfo(apk.path, 0)
        return UpdateLogic.secondaryRefusal(pkg, hash, info?.packageName, codeOf(info), entry) == null
    }

    private fun fail(app: Context, apk: File, e: Exception, kind: ProblemKind, entry: SecondaryEntry) {
        Log.w(TAG, "install stopped: ${e.javaClass.simpleName}")
        dropSession(app, abandon = false)
        settle(entry, kind, e.javaClass.simpleName)
    }

    private fun discard(apk: File) {
        apk.delete()
        Downloads.get(itemId)?.discard()
    }

    private fun commit(app: Context, apk: File, entry: SecondaryEntry): Boolean {
        val installer = app.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
        params.setSize(apk.length())
        params.setAppPackageName(pkg.packageName)
        // An update the owner started is confirmed by the owner; one that started by itself asks Android not to interrupt.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            params.setRequireUserAction(if (auto) PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED else PackageInstaller.SessionParams.USER_ACTION_REQUIRED)
        }
        val id = installer.createSession(params)
        var committed = false
        try {
            installer.openSession(id).use { session ->
                apk.inputStream().use { input -> session.openWrite(pkg.apkName, 0, apk.length()).use { out -> input.copyTo(out, BUFFER_BYTES); session.fsync(out) } }
                val result = Intent("example.hq.spike.update.${pkg.manifestKey}.RESULT").setClass(app, InstallResultReceiver::class.java).setPackage(app.packageName)
                // Mutable because the installer adds its status to the intent.
                val pending = PendingIntent.getBroadcast(app, requestCode, result, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE)
                synchronized(policyLock) {
                    if (authorized != entry) return false
                    prefs(app).edit().putInt(sessionKey, id).putLong(installAtKey, System.currentTimeMillis()).apply()
                    session.commit(pending.intentSender)
                    committed = true
                }
            }
        } finally {
            // A session that never committed would sit in Android's list for days.
            if (!committed) try { installer.abandonSession(id) } catch (_: Exception) {}
        }
        return true
    }

    /** True when [id] is the package install session this app started, so the shared receiver hands its answer here. */
    fun owns(context: Context, id: Int): Boolean = id >= 0 && prefs(context).getInt(sessionKey, NO_SESSION) == id

    /** Android's answer for this package: its confirm screen opens for the owner, and the rest settles the row. */
    fun onResult(context: Context, status: Int, confirm: Intent?, message: String?) {
        when (status) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                prefs(context).edit().putLong(installAtKey, System.currentTimeMillis()).apply()
                flow.update { current -> if (current is SecondaryState.Working) current.copy(confirm = confirm) else current }
                watch(context, UpdateLogic.CONFIRM_WAIT_MS)
                if (!auto) showConfirm(context, confirm)
            }
            PackageInstaller.STATUS_SUCCESS -> {
                dropSession(context, abandon = false)
                discard(File(Downloads.dirOf(context), pkg.apkName))
                retire((flow.value as? SecondaryState.Working)?.entry, installedCode(context))
                if (pkg == SecondaryPackage.Engine) restartOnNewEngine(context.applicationContext)
            }
            else -> {
                Log.w(TAG, "${pkg.manifestKey}: Android refused the install, status $status: $message")
                // After a restart of the app no install is "working" here, but the answer is still worth telling.
                val entry = (flow.value as? SecondaryState.Working)?.entry ?: synchronized(policyLock) { authorized }
                dropSession(context, abandon = false)
                if (entry != null) settle(entry, UpdateLogic.problemOf(status, message) ?: ProblemKind.NotInstalled, UpdateLogic.reasonOf(status, message))
            }
        }
    }

    /**
     * Ends an install that Android neither finished nor refused. A confirm nobody tapped goes back to the offer; an
     * install that went quiet is shown as one that did not finish. Safe to call at any time.
     */
    fun recover(context: Context) {
        val working = flow.value as? SecondaryState.Working ?: return
        val p = prefs(context)
        if (p.getInt(sessionKey, NO_SESSION) == NO_SESSION) return
        val asked = working.confirm != null
        if (!UpdateLogic.installQuiet(p.getLong(installAtKey, 0), System.currentTimeMillis(), asked)) return
        dropSession(context, abandon = true)
        settle(working.entry, if (asked) null else ProblemKind.NoAnswer)
    }

    private fun watch(context: Context, afterMs: Long) {
        val app = context.applicationContext
        scheduler.schedule(
            Runnable { try { recover(app) } catch (e: RuntimeException) { Log.w(TAG, "install watch stopped: ${e.javaClass.simpleName}") } },
            afterMs + 1_000, TimeUnit.MILLISECONDS,
        )
    }

    /** Forgets the install session and, when asked, has Android drop it too. */
    private fun dropSession(context: Context, abandon: Boolean) {
        val p = prefs(context)
        val id = p.getInt(sessionKey, NO_SESSION)
        // The record goes first: abandoning makes Android answer "aborted", and that answer must find nothing it matches.
        p.edit().remove(sessionKey).remove(installAtKey).apply()
        if (abandon && id != NO_SESSION) {
            try { context.packageManager.packageInstaller.abandonSession(id) } catch (e: Exception) { Log.w(TAG, "abandon refused: ${e.javaClass.simpleName}") }
        }
    }

    /** The new engine is on the phone: hq and the bridge are started again from it, once HQ is doing nothing. */
    private fun restartOnNewEngine(context: Context) {
        Thread({
            val until = System.currentTimeMillis() + RESTART_WAIT_MS
            while (Updater.busyNow(context) != null && System.currentTimeMillis() < until) {
                try { Thread.sleep(UpdateLogic.BUSY_POLL_MS) } catch (_: InterruptedException) { break }
            }
            HqRestart.now(context)
        }, TAG).start()
    }

    /** [installed] also retires an offer whose install began before the app was restarted. */
    private fun retire(entry: SecondaryEntry?, installed: Long? = null) = synchronized(policyLock) {
        val done = authorized?.let { it == entry || installed != null && installed >= it.versionCode } == true
        if (done) authorized = null
        flow.value = offerState()
    }

    private fun showConfirm(context: Context, screen: Intent?) {
        if (screen == null) return
        try {
            context.startActivity(Intent(screen).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        } catch (e: Exception) {
            Log.w(TAG, "confirm screen would not open: ${e.javaClass.simpleName}")
        }
    }

    private fun codeOf(info: PackageInfo?): Long = when {
        info == null -> 0
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.P -> info.longVersionCode
        else -> @Suppress("DEPRECATION") info.versionCode.toLong()
    }

    private fun ownCode(context: Context): Long = codeOf(context.packageManager.getPackageInfo(context.packageName, 0))

    /** The package's installed build, if present. */
    private fun installedCode(context: Context): Long? = try {
        codeOf(context.packageManager.getPackageInfo(pkg.packageName, 0))
    } catch (_: PackageManager.NameNotFoundException) {
        null
    }

    private fun prefs(context: Context) = context.getSharedPreferences("update", Context.MODE_PRIVATE)
}
