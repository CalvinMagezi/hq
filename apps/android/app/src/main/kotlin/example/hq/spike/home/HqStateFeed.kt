package example.hq.spike.home

import android.content.Context
import android.os.PowerManager
import android.os.SystemClock
import example.hq.spike.HubService
import example.hq.spike.calendar.AndroidCalendarReader
import example.hq.spike.capture.TaskLine
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.runningHelpers
import example.hq.spike.data.inProgress
import example.hq.spike.data.LaneReport
import example.hq.spike.data.laneQuotas
import example.hq.spike.data.vaultSignals
import example.hq.spike.ui.inbox.InboxSections
import example.hq.spike.ui.inbox.InboxWords
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import org.json.JSONObject

/**
 * Fills [HqStateStore] from the hub poll, and only once the launcher is installed. Reads HQ every [EVERY_MS], or sooner
 * when HQ says something changed or the launcher comes on screen, as long as the phone's screen is on.
 */
object HqStateFeed {
    private const val EVERY_MS = 30_000L
    /** The least between two reads when something changed: a busy helper sends changes many times a minute. */
    private const val CHANGED_MS = 10_000L
    /** The least between two reads when the launcher asked, which means the owner is looking. */
    private const val ASKED_MS = 5_000L
    private const val SHORTEST_WAIT_MS = 250L
    private const val TASK_ROWS = 1
    const val HOME_PACKAGE = "online.agenthq.home"

    @Volatile private var lastAt = 0L
    /** The gap an early read must keep, or [EVERY_MS] when nothing asked for one. */
    @Volatile private var wantedGap = EVERY_MS

    /** HQ said something changed. */
    @JvmStatic
    fun changed() {
        wantedGap = minOf(wantedGap, CHANGED_MS)
    }

    /** The launcher came on screen, or is about to, and wants facts from now. */
    @JvmStatic
    fun launcherAsked() {
        wantedGap = ASKED_MS
        HubService.wakeAlerts()
    }

    /** HQ answers again after a restart or an update, so nothing read before counts. */
    fun reconnected() {
        lastAt = 0L
        changed()
    }

    internal fun waitMs(gap: Long, lastAt: Long, now: Long): Long = (lastAt + gap - now).coerceAtLeast(0)

    /** How long the hub poll may sleep before an early read is due. */
    @JvmStatic
    fun dueInMs(c: Context): Long {
        val gap = wantedGap
        if (gap >= EVERY_MS || !screenOn(c)) return Long.MAX_VALUE
        return waitMs(gap, lastAt, SystemClock.elapsedRealtime()).coerceAtLeast(SHORTEST_WAIT_MS)
    }

    private fun screenOn(c: Context): Boolean = c.getSystemService(PowerManager::class.java)?.isInteractive == true

    /** What the alert poll already knows, so the launcher counts the same approvals the widget does. */
    @JvmStatic
    fun approvals(c: Context, count: Int, newest: String?, items: List<JSONObject>) {
        if (!wanted(c)) return
        HqStateStore.update(c) {
            it.copy(
                // These come from a read that HQ just answered, so HQ is reachable whatever the other reads did.
                bridge = HqState.Bridge.Linked,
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
        if (!wanted(c)) {
            wantedGap = EVERY_MS
            return
        }
        val gap = if (screenOn(c)) wantedGap else EVERY_MS
        if (waitMs(gap, lastAt, now) > 0) return
        lastAt = now
        wantedGap = EVERY_MS
        val client = HqServices.get(c.applicationContext).background
        // Side by side, so the launcher waits for the slowest answer and not for all of them in turn.
        val facts = runBlocking {
            val helpers = async { answered { client.runningHelpers() } }
            val tasks = async { answered { client.inProgress(TASK_ROWS) } }
            val quotas = async { runCatching { client.laneQuotas() }.getOrNull() }
            val notes = async { runCatching { recentNotes(client.vaultSignals().recent) }.getOrNull() }
            Facts(helpers.await(), tasks.await(), quotas.await(), notes.await())
        }
        val events = nextCalendarEvents(AndroidCalendarReader(c.applicationContext))
        HqStateStore.update(c) { merged(it, facts, events) }
    }

    private suspend fun <T> answered(read: suspend () -> T): T? = try {
        read()
    } catch (e: HqUnavailable) {
        null
    }

    /**
     * What the launcher is told after one read. Each list fails on its own and keeps what was read before: one slow
     * list must not make the launcher call HQ unreachable and hide the approvals. Offline is for when neither answered.
     */
    internal fun merged(prev: HqState, facts: Facts, events: List<HqState.CalendarEvent>): HqState {
        if (facts.helpers == null && facts.tasks == null) return prev.copy(bridge = HqState.Bridge.Offline)
        val agents = facts.helpers?.filter { !it.archived && it.alive != false }?.map { r ->
            HqState.AgentFact(r.id, r.label, r.harness, HqState.agentState(r.agentStatus), r.taskTitle, laneQuotaLabel(facts.quotas, r.harness))
        }
        return prev.copy(
            bridge = HqState.Bridge.Linked,
            agents = agents ?: prev.agents,
            tasksRunning = facts.tasks?.second ?: prev.tasksRunning,
            activeTitle = if (facts.tasks == null) prev.activeTitle else facts.tasks.first.firstOrNull()?.title,
            recentNotes = facts.notes ?: prev.recentNotes,
            calendarEvents = events,
        )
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
        val waiting = items.filter { !it.silenced && InboxSections.asks(InboxWords.card(it)) }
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

    internal class Facts(
        val helpers: List<HqClient.HelperRow>?,
        val tasks: Pair<List<TaskLine>, Int>?,
        val quotas: LaneReport?,
        val notes: List<HqState.RecentNote>?,
    )

    private fun wanted(c: Context): Boolean = try {
        c.packageManager.getPackageInfo(HOME_PACKAGE, 0); true
    } catch (e: android.content.pm.PackageManager.NameNotFoundException) { false }
}
