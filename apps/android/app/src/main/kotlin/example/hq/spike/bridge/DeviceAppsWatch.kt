package example.hq.spike.bridge

import android.content.Context
import android.content.Intent
import android.util.Log
import example.hq.spike.usage.Usage
import example.hq.spike.usage.UsageReady
import example.hq.spike.usage.UsageWindow
import example.hq.spike.Bell
import java.io.File
import java.util.function.BooleanSupplier

/**
 * Answers the hub when it asks for the phone's apps (`docs/plans/host-state-tools.md`, slice S6): the hub writes
 * `device-apps.want` and this writes `device-apps.json`, which the hub reads once and deletes. Nothing is written until asked, and
 * nothing leaves the phone from here. Recent apps come from Android's usage statistics and need the owner's small switches and
 * Usage access (the same two things Screen time needs); installed apps are the ones with a launcher icon, which the manifest already
 * lets this app see without the broad all-packages permission. Rules and the deny list: [DeviceAppsRules].
 */
object DeviceAppsWatch {
    private const val TAG = "DeviceAppsWatch"
    private val bell = Bell()

    /** The service is ending: the loop looks at once and ends. */
    @JvmStatic fun wake() = bell.ring()

    @JvmStatic
    fun watch(context: Context, alive: BooleanSupplier) {
        val dir = File(context.filesDir, "hqhome").apply { mkdirs() }
        val want = File(dir, DeviceAppsRules.WANT)
        val file = File(dir, DeviceAppsRules.FILE)
        var seen = want.lastModified()
        val asks = HubAsk(dir, DeviceAppsRules.WANT, bell).apply { startWatching() }
        try {
            while (alive.getAsBoolean()) {
                val stamp = want.lastModified()
                if (stamp != seen) {
                    seen = stamp
                    val kind = runCatching { DeviceAppsRules.kindOf(want.readText()) }.getOrNull()
                    if (kind != null) write(context, file, kind)
                }
                bell.await(HubAsk.LOOK_MS)
            }
        } catch (_: InterruptedException) {
            // The service ended.
        } finally {
            asks.stopWatching()
        }
    }

    private fun write(context: Context, file: File, kind: String) {
        val now = System.currentTimeMillis() / 1000
        val body = runCatching { answer(context, kind, now) }.getOrElse {
            Log.w(TAG, "could not read the apps: ${it.javaClass.simpleName}")
            DeviceAppsRules.refused(kind, now, "unreadable")
        }
        runCatching {
            val part = File(file.path + ".part")
            part.writeText(body)
            if (!part.renameTo(file)) part.delete()
        }
    }

    private fun answer(context: Context, kind: String, now: Long): String {
        val own = context.packageName
        if (kind == "recent") {
            return when (Usage.ready(context)) {
                UsageReady.SwitchOff -> DeviceAppsRules.refused(kind, now, "switch_off")
                UsageReady.NoAccess -> DeviceAppsRules.refused(kind, now, "needs_usage_access")
                UsageReady.Ready -> {
                    val pm = context.packageManager
                    val apps = Usage.rows(context, UsageWindow.Today).mapNotNull { r ->
                        val label = runCatching { pm.getApplicationLabel(pm.getApplicationInfo(r.pkg, 0)).toString() }.getOrNull()
                        label?.let { DeviceAppsRules.App(r.pkg, it, r.ms) }
                    }
                    DeviceAppsRules.recent(now, apps, own)
                }
            }
        }
        val pm = context.packageManager
        val launch = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
        val apps = pm.queryIntentActivities(launch, 0).map {
            DeviceAppsRules.App(it.activityInfo.packageName, it.loadLabel(pm).toString())
        }
        return DeviceAppsRules.installed(now, apps, own)
    }
}
