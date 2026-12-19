package example.hq.spike.home

import android.content.Context
import android.os.SystemClock
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.helpers
import example.hq.spike.data.inProgress
import example.hq.spike.data.HqServices
import kotlinx.coroutines.runBlocking

/** Fills [HqStateStore] from the hub poll. Reads HQ at most every [EVERY_MS], and only once the launcher is installed. */
object HqStateFeed {
    private const val EVERY_MS = 30_000L
    private const val TASK_ROWS = 1
    const val HOME_PACKAGE = "online.agenthq.home"

    @Volatile private var lastAt = 0L

    /** What the alert poll already knows, so the launcher counts the same approvals the widget does. */
    @JvmStatic
    fun approvals(c: Context, count: Int, newest: String?) {
        if (!wanted(c)) return
        HqStateStore.update(c) { it.copy(approvals = count, newestApproval = newest) }
    }

    @JvmStatic
    fun refresh(c: Context) {
        val now = SystemClock.elapsedRealtime()
        if (!wanted(c) || now - lastAt < EVERY_MS) return
        lastAt = now
        val client = HqServices.get(c.applicationContext).background
        try {
            val rows = runBlocking { client.helpers() }.filter { !it.archived && it.alive != false }
            val (top, total) = runBlocking { client.inProgress(TASK_ROWS) }
            HqStateStore.update(c) {
                it.copy(
                    bridge = HqState.Bridge.Linked,
                    agents = rows.map { r -> HqState.AgentFact(r.id, r.label, r.harness, HqState.agentState(r.agentStatus), r.taskTitle) },
                    tasksRunning = total,
                    activeTitle = top.firstOrNull()?.title,
                )
            }
        } catch (e: HqUnavailable) {
            HqStateStore.update(c) { it.copy(bridge = HqState.Bridge.Offline) }
        }
    }

    /** Whether the HQ launcher is installed, so Settings shows its switch. */
    fun launcherInstalled(c: Context): Boolean = wanted(c)

    private fun wanted(c: Context): Boolean = try {
        c.packageManager.getPackageInfo(HOME_PACKAGE, 0); true
    } catch (e: android.content.pm.PackageManager.NameNotFoundException) { false }
}
