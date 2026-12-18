package example.hq.spike.update

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.os.Build
import android.util.Log
import example.hq.spike.download.DlState
import example.hq.spike.download.Downloads
import example.hq.spike.download.Item
import example.hq.spike.measure.DataPurpose
import java.io.File
import java.io.IOException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** Where the HQ home screen update stands. It is offered only for a home package that is already installed. */
sealed interface HomeState {
    data object None : HomeState
    data class Offered(val entry: HomeEntry) : HomeState
    data object Working : HomeState
    data class Failed(val kind: ProblemKind, val entry: HomeEntry) : HomeState
}

/**
 * Keeps the HQ home screen (`online.agenthq.home`) current. The hub never installs it first: only an installed home below the signed
 * manifest's build is offered. The owner starts every install and Android always asks for its OK (never `installWithoutConfirm`).
 * The file comes over the shared download engine (signed size and hash), is hashed again and its package name and build are read
 * from the archive before Android's installer gets it; Android then checks the signature against the installed home.
 */
object HomeUpdater {
    private const val TAG = "hq-home-update"
    private const val ITEM_ID = "update-home"
    private const val REQUEST_CODE = 7002
    private const val KEY_SESSION = "home_session"
    private const val NO_SESSION = -1
    private const val BUFFER_BYTES = 64 * 1024
    const val ACTION_RESULT = "example.hq.spike.update.HOME_RESULT"

    private val flow = MutableStateFlow<HomeState>(HomeState.None)
    val state: StateFlow<HomeState> = flow
    @Volatile private var listening = false

    /** The entry an install in flight is for; the download and Android's answer both settle against it. */
    @Volatile private var target: HomeEntry? = null

    /** After a verified manifest is read: sets or clears the offer. Never throws, so the hub's own update is not affected by it. */
    fun consider(context: Context, m: ChannelManifest, sdk: Int, bucket: Int, ignoreRollout: Boolean) {
        if (flow.value is HomeState.Working) return
        val offer = try { UpdateLogic.homeOffer(m, installedCode(context), sdk, bucket, ignoreRollout) } catch (e: RuntimeException) {
            Log.w(TAG, "home check stopped: ${e.javaClass.simpleName}")
            null
        }
        flow.value = if (offer != null) HomeState.Offered(offer) else HomeState.None
    }

    /** The owner tapped Update on the home row. Blocking only for the hash and the install hand-over; call it off the main thread. */
    fun install(context: Context) {
        val entry = (flow.value as? HomeState.Offered)?.entry ?: (flow.value as? HomeState.Failed)?.entry ?: return
        val app = context.applicationContext
        if (!app.packageManager.canRequestPackageInstalls()) { flow.value = HomeState.Failed(ProblemKind.NotAllowed, entry); return }
        listen(app)
        target = entry
        flow.value = HomeState.Working
        val item = Item(ITEM_ID, "AgentHQ home screen", entry.url, entry.size, entry.sha256, DataPurpose.AppUpdates, entry.size, UpdateLogic.HOME_APK_NAME)
        Downloads.engine(app, item).request()
    }

    private fun listen(app: Context) {
        if (listening) return
        listening = true
        Downloads.listen { item, s -> if (item.id == ITEM_ID) onDownload(app, item, s) }
    }

    private fun onDownload(app: Context, item: Item, s: DlState) {
        val entry = target?.takeIf { flow.value == HomeState.Working && it.url == item.url } ?: return
        when (s) {
            is DlState.Done -> Thread({ verifyThenCommit(app, entry) }, "hq-home-update").start()
            DlState.Ready, is DlState.Cancelled, is DlState.NoSpace -> flow.value = HomeState.Offered(entry)
            is DlState.Mismatch -> flow.value = HomeState.Failed(ProblemKind.NotVerified, entry)
            else -> Unit
        }
    }

    /** Hash, then the archive's own package name and build, then Android's installer; any refusal deletes the file. */
    private fun verifyThenCommit(app: Context, entry: HomeEntry) {
        val apk = File(Downloads.dirOf(app), UpdateLogic.HOME_APK_NAME)
        val info = archiveInfo(app, apk)
        val refusal = if (!apk.exists() || apk.length() != entry.size) HomeRefusal.Hash else UpdateLogic.homeRefusal(UpdateLogic.sha256Of(apk), info?.packageName, codeOf(info), entry)
        if (refusal != null) { discard(apk); flow.value = HomeState.Failed(ProblemKind.NotVerified, entry); return }
        try {
            commit(app, apk)
        } catch (e: IOException) {
            fail(app, apk, e, ProblemKind.NotInstalled, entry)
        } catch (e: SecurityException) {
            fail(app, apk, e, ProblemKind.NotAllowed, entry)
        } catch (e: RuntimeException) {
            fail(app, apk, e, ProblemKind.NotInstalled, entry)
        }
    }

    private fun fail(app: Context, apk: File, e: Exception, kind: ProblemKind, entry: HomeEntry) {
        Log.w(TAG, "install stopped: ${e.javaClass.simpleName}")
        prefs(app).edit().remove(KEY_SESSION).apply()
        discard(apk)
        flow.value = HomeState.Failed(kind, entry)
    }

    private fun discard(apk: File) {
        apk.delete()
        Downloads.get(ITEM_ID)?.discard()
    }

    private fun commit(app: Context, apk: File) {
        val installer = app.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
        params.setSize(apk.length())
        params.setAppPackageName(UpdateLogic.HOME_PACKAGE)
        // The owner always confirms a home update; Android 12's quiet self-update path is for the hub only.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_REQUIRED)
        val id = installer.createSession(params)
        try {
            installer.openSession(id).use { session ->
                apk.inputStream().use { input -> session.openWrite(UpdateLogic.HOME_APK_NAME, 0, apk.length()).use { out -> input.copyTo(out, BUFFER_BYTES); session.fsync(out) } }
                val result = Intent(ACTION_RESULT).setClass(app, InstallResultReceiver::class.java).setPackage(app.packageName)
                // Mutable because the installer adds its status to the intent.
                val pending = PendingIntent.getBroadcast(app, REQUEST_CODE, result, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE)
                prefs(app).edit().putInt(KEY_SESSION, id).apply()
                session.commit(pending.intentSender)
            }
        } catch (e: Exception) {
            // A session that never committed would sit in Android's list for days.
            try { installer.abandonSession(id) } catch (_: Exception) {}
            throw e
        }
    }

    /** True when [id] is the home install session this app started, so the shared receiver hands its answer here. */
    fun owns(context: Context, id: Int): Boolean = id >= 0 && prefs(context).getInt(KEY_SESSION, NO_SESSION) == id

    /** Android's answer for the home session: its confirm screen opens for the owner, and the rest settles the row. */
    fun onResult(context: Context, status: Int, confirm: Intent?, message: String?) {
        when (status) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> showConfirm(context, confirm)
            PackageInstaller.STATUS_SUCCESS -> { done(context); flow.value = HomeState.None }
            else -> {
                val entry = target
                done(context)
                flow.value = if (entry != null) HomeState.Failed(UpdateLogic.problemOf(status, message) ?: ProblemKind.NotInstalled, entry) else HomeState.None
            }
        }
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
        prefs(context).edit().remove(KEY_SESSION).apply()
        File(Downloads.dirOf(context), UpdateLogic.HOME_APK_NAME).delete()
        Downloads.get(ITEM_ID)?.discard()
    }

    private fun archiveInfo(context: Context, apk: File): PackageInfo? =
        context.packageManager.getPackageArchiveInfo(apk.path, 0)

    private fun codeOf(info: PackageInfo?): Long = when {
        info == null -> 0
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.P -> info.longVersionCode
        else -> @Suppress("DEPRECATION") info.versionCode.toLong()
    }

    /** The installed home's build, or null when the package is not installed (then nothing is offered). */
    private fun installedCode(context: Context): Long? = try {
        codeOf(context.packageManager.getPackageInfo(UpdateLogic.HOME_PACKAGE, 0))
    } catch (_: PackageManager.NameNotFoundException) {
        null
    }

    private fun prefs(context: Context) = context.getSharedPreferences("update", Context.MODE_PRIVATE)
}
