package online.agenthq.home

import java.net.URLEncoder

internal enum class ApprovalVerdict(val wire: String) {
    Approve("approve"),
    Deny("deny"),
}

internal const val ASK_OPTION_EXTRA = "ask_option"

/** The launcher's one tap on an ask: the notification id and the option id, sent to the same signature-protected receiver. */
internal fun askBroadcast(id: String, optionId: String): ApprovalBroadcast =
    ApprovalBroadcast(HQ_PACKAGE, APPROVAL_VERDICT_ACTION, mapOf(APPROVAL_ID_EXTRA to id, ASK_OPTION_EXTRA to optionId))

internal const val APPROVAL_VERDICT_ACTION = "online.agenthq.app.action.APPROVAL_VERDICT"
internal const val APPROVAL_ID_EXTRA = "approval_id"
internal const val APPROVAL_VERDICT_EXTRA = "verdict"

/** Exactly what the launcher sends the main app: the approval id and the verdict, nothing else. */
internal data class ApprovalBroadcast(val targetPackage: String, val action: String, val extras: Map<String, String>)

internal fun approvalBroadcast(id: String, verdict: ApprovalVerdict): ApprovalBroadcast =
    ApprovalBroadcast(HQ_PACKAGE, APPROVAL_VERDICT_ACTION, mapOf(APPROVAL_ID_EXTRA to id, APPROVAL_VERDICT_EXTRA to verdict.wire))

/** [reach] is HQ's word for this card: `allow` draws Approve and Deny, `decline` Deny and Open HQ, `open` Open HQ only; null keeps Approve and Deny. */
internal data class ApprovalWidgetRow(val id: String, val helper: String, val summary: String, val reach: String? = null)
/** [choices] is empty unless the server allowed a one-tap answer; then the row says "Open HQ" instead. */
internal data class AskWidgetRow(val id: String, val title: String, val questionId: String?, val choices: List<HqAskChoice>)
internal data class VaultWidgetRow(val path: String, val title: String, val folder: String, val ageMinutes: Long?)
internal data class HelperWidgetRow(
    val id: String?,
    val label: String,
    val harness: String?,
    val state: AgentState,
    val quota: String?,
    val taskTitle: String?,
)
internal data class CalendarWidgetRow(val startMs: Long, val allDay: Boolean, val title: String)
internal data class TaskWidgetRow(val running: Int, val activeTitle: String?)

internal data class TodayWidgetRows(
    val approvalCount: Int = 0,
    val approvals: List<ApprovalWidgetRow> = emptyList(),
    val approvalFailed: Boolean = false,
    val asks: List<AskWidgetRow> = emptyList(),
    val helpers: List<HelperWidgetRow> = emptyList(),
    val taskLine: TaskWidgetRow? = null,
    val vault: List<VaultWidgetRow> = emptyList(),
    val calendar: List<CalendarWidgetRow> = emptyList(),
) {
    val hasContent: Boolean
        get() = approvalCount > 0 || approvals.isNotEmpty() || approvalFailed || asks.isNotEmpty() ||
            helpers.isNotEmpty() || taskLine != null || vault.isNotEmpty() || calendar.isNotEmpty()
}

internal const val APPROVAL_SUMMARY_MAX = 80
internal const val APPROVAL_WHOLE_MAX = 300
internal const val ASK_ROWS_CAP = 3
internal const val ASK_CHOICES_CAP = 2
internal const val VAULT_ROWS_CAP = 4
internal const val HELPER_ROWS_CAP = 5
internal const val CALENDAR_ROWS_CAP = 3
internal const val WIDGET_TITLE_MAX = 60
private const val MINUTE_MS = 60_000L
private const val HOURS_PER_DAY = 24L
private const val MINUTES_PER_HOUR = 60L

internal fun todayWidgetRows(
    state: HqState?,
    locked: Boolean,
    nowMs: Long,
    visibility: TodayWidgetVisibility,
    held: Boolean = false,
): TodayWidgetRows? {
    if (state == null || (!held && state.isStale(nowMs))) return null
    val approvalShown = visibility.shows(TodayWidget.Approvals) && state.approvals > 0
    val approvals = if (approvalShown && !locked) {
        state.approvalItems.take(3).map {
            // A card HQ judged shows its whole plain line: allowing what is cut short would be allowing what was not read.
            val max = if (it.reach != null) APPROVAL_WHOLE_MAX else APPROVAL_SUMMARY_MAX
            // An answer cannot be sent while HQ is away, and the request may have been settled since.
            val reach = if (held) "open" else it.reach
            ApprovalWidgetRow(it.id, it.helper, truncateWidgetText(it.summary.ifBlank { it.helper }, max), reach)
        }
    } else emptyList()
    val approvalFailed = !held && approvalShown && !locked && state.approvalErrorAt != 0L
    val asked = if (held) state.askItems.map { it.copy(questionId = null) } else state.askItems
    val asks = if (approvalShown && !locked) askWidgetRows(asked) else emptyList()
    val helpers = if (visibility.shows(TodayWidget.Helpers) && !locked) helperWidgetRows(state.agents) else emptyList()
    val taskLine = if (!locked && state.tasksRunning > 0 && state.agents.none { !it.taskTitle.isNullOrBlank() }) {
        TaskWidgetRow(state.tasksRunning, state.activeTaskTitle?.takeIf { it.isNotBlank() })
    } else null
    val vault = if (visibility.shows(TodayWidget.RecentVault) && !locked) recentVaultRows(state.recentNotes, nowMs) else emptyList()
    val events = state.calendarEvents.filterNot { it.over(nowMs) }
    val calendar = if (visibility.shows(TodayWidget.Calendar) && !locked) calendarWidgetRows(events) else emptyList()
    return TodayWidgetRows(
        // HQ's count takes in its questions, which have their own card.
        approvalCount = if (approvalShown) (state.approvals - state.askItems.size).coerceAtLeast(0) else 0,
        approvals = approvals,
        approvalFailed = approvalFailed,
        asks = asks,
        helpers = helpers,
        taskLine = taskLine,
        vault = vault,
        calendar = calendar,
    )
}

internal fun askWidgetRows(items: List<HqAsk>): List<AskWidgetRow> = items.take(ASK_ROWS_CAP).map { ask ->
    val choices = if (ask.questionId.isNullOrBlank()) emptyList() else ask.options.take(ASK_CHOICES_CAP)
    AskWidgetRow(ask.id, truncateWidgetText(ask.title.ifBlank { ask.id }, WIDGET_TITLE_MAX), ask.questionId, choices)
}

internal fun recentVaultRows(notes: List<HqRecentNote>, nowMs: Long): List<VaultWidgetRow> =
    notes.take(VAULT_ROWS_CAP).mapNotNull { note ->
        val path = note.path.trim().takeIf { it.isNotEmpty() } ?: return@mapNotNull null
        val title = truncateWidgetText(
            note.title.trim().ifEmpty { path.substringAfterLast('/').removeSuffix(".md") },
            WIDGET_TITLE_MAX,
        )
        val folder = note.folder.trim().ifEmpty { folderTrail(path) }
        VaultWidgetRow(path, title, folder, ageMinutes(note.modifiedAtMs, nowMs))
    }

internal fun helperWidgetRows(agents: List<HqAgent>): List<HelperWidgetRow> =
    agents.sortedBy { if (it.state == AgentState.WAITING) 0 else 1 }.take(HELPER_ROWS_CAP).map { agent ->
        val harness = agent.harness?.trim()?.takeIf { it.isNotEmpty() }
        HelperWidgetRow(
            id = agent.id?.trim()?.takeIf { it.isNotEmpty() },
            label = agent.name?.trim()?.takeIf { it.isNotEmpty() } ?: harness.orEmpty(),
            harness = harness,
            state = agent.state,
            quota = agent.quota?.trim()?.takeIf { it.isNotEmpty() },
            taskTitle = agent.taskTitle?.trim()?.takeIf { it.isNotEmpty() },
        )
    }

internal fun calendarWidgetRows(events: List<HqCalendarEvent>): List<CalendarWidgetRow> =
    events.filter { it.title.isNotBlank() && it.startMs > 0L }
        .sortedBy { it.startMs }
        .take(CALENDAR_ROWS_CAP)
        .map { CalendarWidgetRow(it.startMs, it.allDay, truncateWidgetText(it.title.trim(), WIDGET_TITLE_MAX)) }

private fun folderTrail(path: String): String {
    val folders = path.substringBeforeLast('/', "").split('/').filter { it.isNotEmpty() }
    return folders.drop(1).joinToString(" › ").ifEmpty { folders.joinToString(" › ") }
}

private fun ageMinutes(modifiedAtMs: Long, nowMs: Long): Long? =
    if (modifiedAtMs <= 0L) null else (nowMs - modifiedAtMs).coerceAtLeast(0L) / MINUTE_MS

internal fun truncateWidgetText(text: String, max: Int): String {
    val clean = text.replace(Regex("\\s+"), " ").trim()
    return if (clean.length <= max) clean else clean.take(max - 1).trimEnd() + "…"
}

internal fun noteHqLink(path: String): String =
    "hq://notes/" + path.split('/').joinToString("/") { URLEncoder.encode(it, "UTF-8").replace("+", "%20") }

internal fun helperHqLink(id: String?): String =
    id?.trim()?.takeIf { it.isNotEmpty() }?.let { "hq://helpers/" + URLEncoder.encode(it, "UTF-8").replace("+", "%20") } ?: "hq://helpers"
