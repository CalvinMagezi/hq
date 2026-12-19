package example.hq.spike.update

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.os.Build
import android.util.Log
import example.hq.spike.R
import example.hq.spike.download.DlState
import example.hq.spike.download.Downloads
import example.hq.spike.download.Item
import example.hq.spike.measure.DataPurpose
import java.io.File
import java.io.IOException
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
    data class Failed(val kind: ProblemKind, val entry: SecondaryEntry) : SecondaryState
}

/** Downloads an owner-requested upgrade, verifies the archive, and hands it to Android for confirmation. */
class SecondaryUpdater private constructor(private val pkg: SecondaryPackage) {
    companion object {
        private const val TAG = "hq-secondary-update"
        private const val HOME_REQUEST_CODE = 7002
        private const val KEYS_REQUEST_CODE = 7003
        private const val NO_SESSION = -1
        private const val BUFFER_BYTES = 64 * 1024

        private val updaters = SecondaryPackage.entries.associateWith(::SecondaryUpdater)

        fun forPackage(pkg: SecondaryPackage): SecondaryUpdater = updaters.getValue(pkg)
    }

    private val itemId = "update-${pkg.manifestKey}"
    private val sessionKey = "${pkg.manifestKey}_session"
    private val requestCode = when (pkg) {
        SecondaryPackage.Home -> HOME_REQUEST_CODE
        SecondaryPackage.Keys -> KEYS_REQUEST_CODE
    }
    private val flow = MutableStateFlow<SecondaryState>(SecondaryState.None)
    val state: StateFlow<SecondaryState> = flow
    private val listening = java.util.concurrent.atomic.AtomicBoolean()
    private val policyLock = Any()
    private var authorized: SecondaryEntry? = null

    /** Refresh the offer using an already verified channel manifest. */
    fun consider(context: Context, m: ChannelManifest, sdk: Int, bucket: Int, ignoreRollout: Boolean) {
        val entry = try {
            UpdateLogic.secondaryOffer(m, pkg, installedCode(context), sdk, bucket, ignoreRollout)
        } catch (e: RuntimeException) {
            Log.w(TAG, "package check stopped: ${e.javaClass.simpleName}")
            null
        }
        setOffer(entry)
    }

    /** Invalidate offers from the previously selected update channel. */
    fun clearOffer() = setOffer(null)

    private fun setOffer(entry: SecondaryEntry?) = synchronized(policyLock) {
        authorized = entry
        flow.update { current ->
            if (current is SecondaryState.Working) current else offerState()
        }
    }

    private fun offerState(): SecondaryState = authorized?.let { SecondaryState.Offered(it) } ?: SecondaryState.None

    private fun settle(entry: SecondaryEntry, problem: ProblemKind? = null) = synchronized(policyLock) {
        flow.value = if (authorized == entry && problem != null) SecondaryState.Failed(problem, entry) else offerState()
    }

    /** Start the download in response to the owner's tap. Call off the main thread. */
    fun install(context: Context) {
        val current = flow.value
        if (current is SecondaryState.Working && current.confirm != null) {
            showConfirm(context, current.confirm)
            return
        }
        val entry = when (current) {
            is SecondaryState.Offered -> current.entry
            is SecondaryState.Failed -> current.entry
            else -> return
        }
        val app = context.applicationContext
        val item = Item(itemId, app.getString(label), entry.url, entry.size, entry.sha256, DataPurpose.AppUpdates, entry.size, pkg.apkName)
        val working = SecondaryState.Working(entry, item)
        if (!flow.compareAndSet(current, working)) return
        try {
            if (!app.packageManager.canRequestPackageInstalls()) {
                settle(entry, ProblemKind.NotAllowed)
                return
            }
            val id = prefs(app).getInt(sessionKey, NO_SESSION)
            if (id != NO_SESSION && app.packageManager.packageInstaller.getSessionInfo(id) != null) {
                settle(entry)
                return
            }
            if (listening.compareAndSet(false, true)) {
                Downloads.listen { changed, state -> if (changed.id == itemId) onDownload(app, changed, state) }
            }
            Downloads.engine(app, item).request()
        } catch (e: RuntimeException) {
            Log.w(TAG, "download request stopped: ${e.javaClass.simpleName}")
            settle(entry, ProblemKind.NotInstalled)
        }
    }

    private val label: Int get() = when (pkg) {
        SecondaryPackage.Home -> R.string.home_upd_title
        SecondaryPackage.Keys -> R.string.keys_upd_title
    }

    private fun onDownload(app: Context, item: Item, state: DlState) {
        val working = (flow.value as? SecondaryState.Working)?.takeIf { !it.verifying && it.item == item } ?: return
        when (state) {
            is DlState.Done -> if (flow.compareAndSet(working, working.copy(verifying = true))) {
                Thread({ verifyThenCommit(app, working.entry) }, TAG).start()
            } else Unit
            is DlState.Cancelled -> settle(working.entry)
            is DlState.Mismatch -> settle(working.entry, ProblemKind.NotVerified)
            else -> Unit
        }
    }

    private fun verifyThenCommit(app: Context, entry: SecondaryEntry) {
        val apk = File(Downloads.dirOf(app), pkg.apkName)
        try {
            if (!verified(app, apk, entry)) {
                discard(apk)
                settle(entry, ProblemKind.NotVerified)
                return
            }
            if (installedCode(app)?.let { it < entry.versionCode } != true) {
                discard(apk)
                retire(entry)
                return
            }
            if (!commit(app, apk, entry)) {
                discard(apk)
                settle(entry)
            }
        } catch (e: IOException) {
            fail(app, apk, e, ProblemKind.NotInstalled, entry)
        } catch (e: SecurityException) {
            fail(app, apk, e, ProblemKind.NotAllowed, entry)
        } catch (e: RuntimeException) {
            fail(app, apk, e, ProblemKind.NotInstalled, entry)
        }
    }

    private fun verified(app: Context, apk: File, entry: SecondaryEntry): Boolean {
        if (!apk.isFile || apk.length() != entry.size) return false
        val hash = UpdateLogic.sha256Of(apk)
        val info = app.packageManager.getPackageArchiveInfo(apk.path, 0)
        return UpdateLogic.secondaryRefusal(pkg, hash, info?.packageName, codeOf(info), entry) == null
    }

    private fun fail(app: Context, apk: File, e: Exception, kind: ProblemKind, entry: SecondaryEntry) {
        Log.w(TAG, "install stopped: ${e.javaClass.simpleName}")
        prefs(app).edit().remove(sessionKey).apply()
        discard(apk)
        settle(entry, kind)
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
        // Secondary packages always require the owner's confirmation.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_REQUIRED)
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
                    prefs(app).edit().putInt(sessionKey, id).apply()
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
                flow.update { current -> if (current is SecondaryState.Working) current.copy(confirm = confirm) else current }
                showConfirm(context, confirm)
            }
            PackageInstaller.STATUS_SUCCESS -> {
                val entry = (flow.value as? SecondaryState.Working)?.entry
                done(context)
                retire(entry)
            }
            else -> {
                val entry = (flow.value as? SecondaryState.Working)?.entry
                done(context)
                if (entry != null) settle(entry, UpdateLogic.problemOf(status, message) ?: ProblemKind.NotInstalled)
            }
        }
    }

    private fun retire(entry: SecondaryEntry?) = synchronized(policyLock) {
        if (authorized == entry) authorized = null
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

    private fun done(context: Context) {
        prefs(context).edit().remove(sessionKey).apply()
        discard(File(Downloads.dirOf(context), pkg.apkName))
    }

    private fun codeOf(info: PackageInfo?): Long = when {
        info == null -> 0
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.P -> info.longVersionCode
        else -> @Suppress("DEPRECATION") info.versionCode.toLong()
    }

    /** The package's installed build, if present. */
    private fun installedCode(context: Context): Long? = try {
        codeOf(context.packageManager.getPackageInfo(pkg.packageName, 0))
    } catch (_: PackageManager.NameNotFoundException) {
        null
    }

    private fun prefs(context: Context) = context.getSharedPreferences("update", Context.MODE_PRIVATE)
}
