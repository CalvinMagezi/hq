package example.hq.spike.usage

import android.app.AppOpsManager
import android.app.usage.UsageStatsManager
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.Process
import example.hq.spike.control.ControlCore
import example.hq.spike.control.PhoneControl
import example.hq.spike.control.Rung
import java.time.ZoneId

/** Why a look at screen time cannot be shown, or that it can. */
enum class UsageReady { SwitchOff, NoAccess, Ready }

data class UsageLine(val pkg: String, val label: String, val ms: Long)

data class UsageSnapshot(val totalMs: Long, val lines: List<UsageLine>)

/**
 * Reads app use from Android's own usage statistics, for the owner's own screen. It needs two things: the owner's small-switches
 * switch (rung 1) and the Usage access the owner gives in Android's settings. Each call asks Android; nothing is cached or saved.
 */
object Usage {
    /** The launcher's own time on screen is the home screen, not an app the owner chose to open. */
    private val SKIP = setOf("online.agenthq.home")

    fun ready(c: Context): UsageReady {
        PhoneControl.attach(c)
        if (!ControlCore.allows(PhoneControl.state(), Rung.Switches, System.currentTimeMillis())) return UsageReady.SwitchOff
        return if (hasAccess(c)) UsageReady.Ready else UsageReady.NoAccess
    }

    fun hasAccess(c: Context): Boolean {
        val ops = c.getSystemService(AppOpsManager::class.java) ?: return false
        val mode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ops.unsafeCheckOpNoThrow(AppOpsManager.OPSTR_GET_USAGE_STATS, Process.myUid(), c.packageName)
        } else {
            @Suppress("DEPRECATION") ops.checkOpNoThrow(AppOpsManager.OPSTR_GET_USAGE_STATS, Process.myUid(), c.packageName)
        }
        return mode == AppOpsManager.MODE_ALLOWED
    }

    /** Raw rows for the window, or empty when it cannot be shown. Call off the main thread. */
    fun rows(c: Context, window: UsageWindow, nowMs: Long = System.currentTimeMillis()): List<AppUse> {
        if (ready(c) != UsageReady.Ready) return emptyList()
        val usm = c.getSystemService(Context.USAGE_STATS_SERVICE) as? UsageStatsManager ?: return emptyList()
        val from = UsageCore.fromMs(window, nowMs, ZoneId.systemDefault())
        return usm.queryAndAggregateUsageStats(from, nowMs).values.map { AppUse(it.packageName, it.totalTimeInForeground) }
    }

    /** What the owner's Settings shows: the top apps with their names. An app Android cannot name is left out. */
    fun snapshot(c: Context, window: UsageWindow, n: Int = 5): UsageSnapshot {
        val rows = rows(c, window)
        val pm = c.packageManager
        val lines = UsageCore.top(rows, c.packageName, n * 2, SKIP).mapNotNull { r ->
            val label = try { pm.getApplicationLabel(pm.getApplicationInfo(r.pkg, 0)).toString() } catch (e: PackageManager.NameNotFoundException) { null }
            label?.let { UsageLine(r.pkg, it, r.ms) }
        }.take(n)
        return UsageSnapshot(UsageCore.totalMs(rows, c.packageName, SKIP), lines)
    }

    /** The package ids and times the HQ launcher may ask for, for its suggestions. Same filters as above. */
    fun forLauncher(c: Context, n: Int): List<AppUse> = UsageCore.top(rows(c, UsagePrefs.window(c)), c.packageName, n, SKIP)
}
