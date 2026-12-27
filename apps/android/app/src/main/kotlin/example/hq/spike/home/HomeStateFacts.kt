package example.hq.spike.home

import example.hq.spike.AlertPoster
import example.hq.spike.calendar.CalendarInstance
import example.hq.spike.calendar.CalendarReader
import example.hq.spike.calendar.CalendarStoreException
import example.hq.spike.data.HqClient
import example.hq.spike.data.ReachFacts
import example.hq.spike.data.LaneReport
import example.hq.spike.data.LaneWindow
import example.hq.spike.data.SANDBOX_GRANTS_SOURCE
import example.hq.spike.data.Instants
import example.hq.spike.ui.chat.blocks.Plain
import example.hq.spike.ui.inbox.CardKind
import example.hq.spike.ui.inbox.InboxCard
import example.hq.spike.ui.inbox.InboxSections
import example.hq.spike.ui.inbox.InboxWords
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeParseException
import org.json.JSONObject

internal const val APPROVAL_ITEMS_CAP = 3
internal const val APPROVAL_SUMMARY_MAX = 80
internal const val RECENT_NOTES_CAP = 4
internal const val RECENT_TITLE_MAX = 60
internal const val CALENDAR_EVENTS_CAP = 3
internal const val ASK_ITEMS_CAP = 3
internal const val ASK_TITLE_MAX = 60
internal const val ASK_CHOICE_MAX = 20

internal enum class ApprovalRoute { Dialog, Sandbox, Approval }

private val HELPER_SESSION = Regex("^(?:Helper|Harness session) '(.+?)'")
private val WHITESPACE = Regex("\\s+")

/** The server's approval title says "HQ wants to run a command on laptop"; the approver and tool live in the item. */
internal fun approvalItems(items: List<JSONObject>): List<HqState.ApprovalItem> =
    approvalItemsFromInbox(items.mapNotNull { runCatching { AlertPoster.itemOf(it) }.getOrNull() })

internal fun approvalItemsFromInbox(items: List<HqClient.InboxItem>): List<HqState.ApprovalItem> =
    items.filter(::asksTheOwner).mapNotNull(::approvalItem).take(APPROVAL_ITEMS_CAP)

/** The open questions HQ asked, for the launcher. Buttons ride along only for the one-question, low-risk ask the server marked quick. */
internal fun askItemsFromInbox(items: List<HqClient.InboxItem>): List<HqState.AskItem> =
    items.filter(::asksTheOwner).mapNotNull(::askItem).take(ASK_ITEMS_CAP)

private fun asksTheOwner(item: HqClient.InboxItem): Boolean = !item.silenced && InboxSections.asks(InboxWords.card(item))

internal fun askItem(item: HqClient.InboxItem): HqState.AskItem? {
    val ask = item.ask?.takeIf { it.open && it.status != "snoozed" } ?: return null
    val title = truncate(Plain.oneLine(ask.title.ifBlank { item.title }).replace(WHITESPACE, " ").trim(), ASK_TITLE_MAX)
    if (title.isBlank()) return null
    val quick = ask.quick?.takeIf { ask.risk == "R0" || ask.risk == "R1" }
    return HqState.AskItem(
        item.id,
        title,
        quick?.questionId,
        quick?.options.orEmpty().map { HqState.AskChoice(it.id, truncate(it.label.trim(), ASK_CHOICE_MAX)) },
    )
}

internal fun asksFromJson(items: List<JSONObject>): List<HqState.AskItem> =
    askItemsFromInbox(items.mapNotNull { runCatching { AlertPoster.itemOf(it) }.getOrNull() })

internal fun approvalItem(item: HqClient.InboxItem): HqState.ApprovalItem? {
    approvalRoute(item) ?: return null
    val card = InboxWords.card(item)
    val helper = approvalHelper(item)
    // A request HQ judged carries its plain line of the whole request, so the card shows what is being allowed and HQ's word for what it may offer.
    val reach = item.reach
    val summary = reach?.line ?: approvalSummary(item, card, helper)
    if (summary.isBlank()) return null
    // A request HQ did not judge and that is cut short here may be refused from the home screen, not allowed: the rest was not read.
    val cut = reach == null && item.approval == null && approvalRoute(item) == ApprovalRoute.Approval && summary.endsWith("…")
    return HqState.ApprovalItem(item.id, helper, summary, if (cut) ReachFacts.DECLINE else reach?.at(ReachFacts.HOME))
}

internal fun approvalRoute(item: HqClient.InboxItem): ApprovalRoute? {
    val card = InboxWords.card(item)
    return when {
        item.dialog != null && !item.dialog.answered -> ApprovalRoute.Dialog
        card.kind == CardKind.SandboxGrant -> ApprovalRoute.Sandbox
        card.kind == CardKind.Approval -> ApprovalRoute.Approval
        else -> null
    }
}

internal fun approvalHelper(item: HqClient.InboxItem): String {
    HELPER_SESSION.find(item.title.trim())?.groupValues?.get(1)?.trim()?.takeIf { it.isNotEmpty() }?.let { return it }
    val helperSource = item.sourceTask == "session-supervisor" || item.sourceTask == "session_chat" ||
        item.sourceTask == SANDBOX_GRANTS_SOURCE || item.dialog != null
    return if (helperSource) "A helper" else "HQ"
}

internal fun approvalSummary(item: HqClient.InboxItem, card: InboxCard, helper: String): String {
    val tool = item.approval?.tool?.trim()?.takeIf { it.isNotEmpty() }
    val dialog = card.dialog
    val text = when {
        dialog != null -> {
            val question = listOfNotNull(dialog.question, dialog.command).joinToString(" ").trim()
            val kind = dialog.kind.trim().takeIf { it.isNotEmpty() && it != "other" }
            when {
                kind != null && question.isNotEmpty() -> "$helper asks to use $kind: $question"
                question.isNotEmpty() -> "$helper asks: $question"
                else -> "$helper: ${card.body.ifBlank { card.title }}"
            }
        }
        tool != null -> "$helper wants to use $tool"
        card.kind == CardKind.SandboxGrant -> card.title.ifBlank { "$helper: ${card.body}" }
        else -> "$helper: ${card.fullBody.ifBlank { card.body }.ifBlank { card.title }}"
    }
    return truncateSummary(text)
}

internal fun truncateSummary(text: String): String = truncate(Plain.oneLine(text).replace(WHITESPACE, " ").trim(), APPROVAL_SUMMARY_MAX)

private fun truncate(text: String, max: Int): String =
    if (text.length <= max) text else text.take(max - 1).trimEnd() + "…"

internal fun recentNotes(items: List<HqClient.NoteItem>): List<HqState.RecentNote> =
    items.mapNotNull { item ->
        val path = item.path.trim().takeIf { it.isNotEmpty() } ?: return@mapNotNull null
        val title = item.title.trim().ifEmpty { path.substringAfterLast('/').removeSuffix(".md") }
        HqState.RecentNote(
            path = path,
            title = truncate(title, RECENT_TITLE_MAX),
            folder = folderTrail(path),
            modifiedAtMs = parseInstant(item.mtime)?.toEpochMilli() ?: 0L,
        )
    }.sortedByDescending { it.modifiedAtMs }.take(RECENT_NOTES_CAP)

internal fun folderTrail(path: String): String {
    val folders = path.substringBeforeLast('/', "").split('/').filter { it.isNotEmpty() }
    return folders.drop(1).joinToString(" › ").ifEmpty { folders.joinToString(" › ") }
}

private fun parseInstant(text: String?): Instant? = try {
    Instants.parse(text)
} catch (e: DateTimeParseException) {
    null
}

internal fun laneOfHarness(harness: String): String = when (harness.trim().lowercase()) {
    "claude-code" -> "claude"
    "github-copilot", "copilot-cli" -> "copilot"
    "antigravity" -> "agy"
    else -> harness.trim().lowercase()
}

/** The last logged remaining allowance of a harness's lane, or null when no lane reading says anything. Never a placeholder. */
internal fun laneQuotaLabel(report: LaneReport?, harness: String): String? {
    if (report == null || !report.enabled) return null
    val lane = laneOfHarness(harness)
    val windows = report.lanes
        .filter { it.lane == lane && it.confidence != "unknown" }
        .flatMap { it.windows.filter(::hasQuotaText) }
    val best = windows.maxByOrNull { it.usedPercent ?: -1.0 } ?: return null
    return quotaText(best)
}

private fun hasQuotaText(window: LaneWindow): Boolean =
    !window.expired && (!window.remaining.isNullOrBlank() || window.usedPercent != null)

private fun quotaText(window: LaneWindow): String? {
    window.remaining?.trim()?.takeIf { it.isNotEmpty() }?.let { return it }
    val used = window.usedPercent ?: return null
    return "${(100.0 - used).toInt().coerceIn(0, 100)}% left"
}

internal fun calendarFacts(instances: List<CalendarInstance>, nowMs: Long, endMs: Long): List<HqState.CalendarEvent> =
    instances.filter { it.visible && it.endMs > nowMs && it.beginMs < endMs && (it.endMs > it.beginMs || it.beginMs >= nowMs) }
        .sortedWith(compareBy({ it.beginMs }, { it.eventId }))
        .take(CALENDAR_EVENTS_CAP)
        .map { HqState.CalendarEvent(it.beginMs, it.endMs, it.allDay, it.title) }

/** Reads the next three events today and tomorrow, on the phone only. Empty when calendar permission is not given. */
internal fun nextCalendarEvents(reader: CalendarReader, nowMs: Long = System.currentTimeMillis(), zone: ZoneId = ZoneId.systemDefault()): List<HqState.CalendarEvent> {
    if (!reader.hasPermission()) return emptyList()
    val today = Instant.ofEpochMilli(nowMs).atZone(zone).toLocalDate()
    val startOfToday = today.atStartOfDay(zone).toInstant().toEpochMilli()
    val endOfTomorrow = today.plusDays(2).atStartOfDay(zone).toInstant().toEpochMilli()
    val instances = try {
        reader.instances(startOfToday, endOfTomorrow)
    } catch (e: CalendarStoreException) {
        return emptyList()
    } catch (e: SecurityException) {
        return emptyList()
    }
    return calendarFacts(instances, nowMs, endOfTomorrow)
}
