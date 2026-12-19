package example.hq.spike.home

import android.content.Context
import android.os.SystemClock
import example.hq.spike.calendar.AndroidCalendarReader
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.helpers
import example.hq.spike.data.inProgress
import example.hq.spike.data.laneQuotas
import example.hq.spike.data.vaultSignals
import example.hq.spike.ui.inbox.CardKind
import example.hq.spike.ui.inbox.InboxWords
import kotlinx.coroutines.runBlocking
import org.json.JSONObject

/** Fills [HqStateStore] from the hub poll. Reads HQ at most every [EVERY_MS], and only once the launcher is installed. */
object HqStateFeed {
    private const val EVERY_MS = 30_000L
    private const val TASK_ROWS = 1
    const val HOME_PACKAGE = "online.agenthq.home"

    @Volatile private var lastAt = 0L

    /** What the alert poll already knows, so the launcher counts the same approvals the widget does. */
    @JvmStatic
    fun approvals(c: Context, count: Int, newest: String?, items: List<JSONObject>) {
        if (!wanted(c)) return
        HqStateStore.update(c) {
            it.copy(
                approvals = count,
                newestApproval = newest,
                approvalItems = approvalItems(items),
                askItems = asksFromJson(items),
                approvalErrorAt = 0L,
            )
        }
    }

    /** Kept for a caller that has only the count; the approval widget reads the item list through the overload above. */
    @JvmStatic
    fun approvals(c: Context, count: Int, newest: String?) = approvals(c, count, newest, emptyList())

    @JvmStatic
    fun refresh(c: Context) {
        val now = SystemClock.elapsedRealtime()
        if (!wanted(c) || now - lastAt < EVERY_MS) return
        lastAt = now
        val client = HqServices.get(c.applicationContext).background
        try {
            val rows = runBlocking { client.helpers() }.filter { !it.archived && it.alive != false }
            val (top, total) = runBlocking { client.inProgress(TASK_ROWS) }
            val quotas = runCatching { runBlocking { client.laneQuotas() } }.getOrNull()
            val notes = runCatching { recentNotes(runBlocking { client.vaultSignals() }.recent) }.getOrNull()
            val events = nextCalendarEvents(AndroidCalendarReader(c.applicationContext))
            HqStateStore.update(c) {
                it.copy(
                    bridge = HqState.Bridge.Linked,
                    agents = rows.map { r ->
                        HqState.AgentFact(r.id, r.label, r.harness, HqState.agentState(r.agentStatus), r.taskTitle, laneQuotaLabel(quotas, r.harness))
                    },
                    tasksRunning = total,
                    activeTitle = top.firstOrNull()?.title,
                    recentNotes = notes ?: it.recentNotes,
                    calendarEvents = events,
                )
            }
        } catch (e: HqUnavailable) {
            HqStateStore.update(c) { it.copy(bridge = HqState.Bridge.Offline) }
        }
    }

    /** Refreshes now, for a permission answer that just changed what waits. */
    @JvmStatic
    fun refreshNow(c: Context) {
        lastAt = 0L
        refresh(c)
    }

    /** Rewrites the waiting requests from a fresh pending list, reporting whether the answer failed. */
    internal fun applyInbox(c: Context, items: List<HqClient.InboxItem>, failed: Boolean) {
        if (!wanted(c)) return
        val waiting = items.filter { !it.silenced && InboxWords.card(it).kind != CardKind.Update }
        val now = System.currentTimeMillis()
        HqStateStore.update(c) {
            it.copy(
                approvals = waiting.size,
                newestApproval = waiting.firstOrNull()?.title?.ifBlank { null },
                approvalItems = approvalItemsFromInbox(waiting),
                askItems = askItemsFromInbox(waiting),
                approvalErrorAt = if (failed) now else 0L,
            )
        }
    }

    internal fun applyFailure(c: Context) {
        if (!wanted(c)) return
        HqStateStore.update(c) { it.copy(approvalErrorAt = System.currentTimeMillis()) }
    }

    /** Whether the HQ launcher is installed, so Settings shows its switch. */
    fun launcherInstalled(c: Context): Boolean = wanted(c)

    private fun wanted(c: Context): Boolean = try {
        c.packageManager.getPackageInfo(HOME_PACKAGE, 0); true
    } catch (e: android.content.pm.PackageManager.NameNotFoundException) { false }
}
