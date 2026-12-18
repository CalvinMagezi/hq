package online.agenthq.home

import java.text.Normalizer
import java.util.Locale

private const val APP_RESULT_LIMIT = 8
private val CombiningMarks = Regex("\\p{M}+")
private enum class AppMatch { WORD_PREFIX, SUBSTRING }

internal fun normalizeSearch(text: String): String =
    Normalizer.normalize(text, Normalizer.Form.NFD).replace(CombiningMarks, "").lowercase(Locale.ROOT)

internal fun <T> rankApps(appsInLabelOrder: List<T>, query: String, label: (T) -> String): List<T> {
    val needle = normalizeSearch(query.trim())
    if (needle.isEmpty()) return emptyList()
    return appsInLabelOrder.mapNotNull { app ->
        appMatch(normalizeSearch(label(app)), needle)?.let { app to it }
    }.sortedBy { it.second }.take(APP_RESULT_LIMIT).map { it.first }
}

private fun appMatch(label: String, needle: String): AppMatch? {
    var offset = label.indexOf(needle)
    if (offset < 0) return null
    while (offset >= 0) {
        if (offset == 0 || !Character.isLetterOrDigit(label.codePointBefore(offset))) return AppMatch.WORD_PREFIX
        offset = label.indexOf(needle, startIndex = offset + 1)
    }
    return AppMatch.SUBSTRING
}

internal enum class HqDestination(val uri: String) {
    CHAT("hq://chat"),
    TASKS("hq://tasks"),
    INBOX("hq://inbox"),
}

internal data class HqSearchRow(
    val title: String,
    val destination: HqDestination,
    val taskTitle: String? = null,
    val agentState: AgentState? = null,
)

internal fun hqSearchRows(state: HqState?, locked: Boolean, query: String): List<HqSearchRow> {
    if (locked || state == null) return emptyList()
    val needle = normalizeSearch(query.trim())
    if (needle.isEmpty()) return emptyList()
    return buildList {
        state.agents.forEach { agent ->
            val name = agent.name ?: return@forEach
            add(HqSearchRow(name, HqDestination.CHAT, agent.taskTitle, agent.state))
        }
        state.activeTaskTitle?.let { add(HqSearchRow(it, HqDestination.TASKS)) }
        state.newestApprovalTitle?.let { add(HqSearchRow(it, HqDestination.INBOX)) }
    }.filter { row ->
        normalizeSearch(row.title).contains(needle) ||
            row.taskTitle?.let { normalizeSearch(it).contains(needle) } == true
    }
}
