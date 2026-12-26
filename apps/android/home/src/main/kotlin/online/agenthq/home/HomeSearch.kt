package online.agenthq.home

import java.text.Normalizer
import java.util.Locale

private const val APP_RESULT_LIMIT = 8
private const val NOTE_RESULT_LIMIT = 5
private const val EVENT_RESULT_LIMIT = 3
private const val INITIALS_MIN_LENGTH = 2
private const val TYPO_MIN_LENGTH = 4
private val CombiningMarks = Regex("\\p{M}+")
private val Spaces = Regex("\\s+")
private val NotLetterOrDigit = Regex("[^\\p{L}\\p{N}]+")
private enum class AppMatch { WORD_PREFIX, SUBSTRING, TYPO }

/** An app's name made ready for searching once, so typing only compares. */
internal class SearchLabel(name: String) {
    val plain = normalizeSearch(name)
    val initials = initialsOf(name)
    val words by lazy { plain.split(NotLetterOrDigit) }
}

internal fun normalizeSearch(text: String): String =
    Normalizer.normalize(text, Normalizer.Form.NFD).replace(CombiningMarks, "").lowercase(Locale.ROOT)

/**
 * The apps a query means. Starting a word or typing initials beats a match inside a word, and among
 * equals the app more likely wanted now ([useOrder], lower is likelier) comes first. A query with a
 * slip in it only finds anything when nothing matches as typed.
 */
internal fun <T> rankApps(
    appsInLabelOrder: List<T>,
    query: String,
    useOrder: (T) -> Int = { Int.MAX_VALUE },
    label: (T) -> SearchLabel,
): List<T> {
    val needle = normalizeSearch(query.trim())
    if (needle.isEmpty()) return emptyList()
    val found = appsInLabelOrder.mapNotNull { app -> appMatch(label(app), needle)?.let { app to it } }
    val asTyped = found.filter { it.second != AppMatch.TYPO }
    return asTyped.ifEmpty { found }
        .sortedWith(compareBy<Pair<T, AppMatch>> { it.second }.thenBy { useOrder(it.first) })
        .take(APP_RESULT_LIMIT).map { it.first }
}

private fun appMatch(name: SearchLabel, needle: String): AppMatch? {
    val label = name.plain
    var offset = label.indexOf(needle)
    val inside = offset >= 0
    while (offset >= 0) {
        if (offset == 0 || !Character.isLetterOrDigit(label.codePointBefore(offset))) return AppMatch.WORD_PREFIX
        offset = label.indexOf(needle, startIndex = offset + 1)
    }
    if (needle.length >= INITIALS_MIN_LENGTH && name.initials.startsWith(needle)) return AppMatch.WORD_PREFIX
    if (inside) return AppMatch.SUBSTRING
    if (needle.length >= TYPO_MIN_LENGTH && name.words.any { startsWithOneSlip(it, needle) }) {
        return AppMatch.TYPO
    }
    return null
}

/** "gm" for Google Maps, "wa" for WhatsApp: the first letter of each word, a new capital starting one. */
private fun initialsOf(label: String): String {
    val letters = label.filterIndexed { i, c ->
        c.isLetterOrDigit() &&
            (i == 0 || !label[i - 1].isLetterOrDigit() || (c.isUpperCase() && label[i - 1].isLowerCase()))
    }
    return normalizeSearch(letters)
}

/** Whether [word] begins with [needle] give or take one wrong, missing, extra or swapped letter. */
private fun startsWithOneSlip(word: String, needle: String): Boolean {
    val n = needle.length
    if (word.length < n - 1) return false
    if (word.length == n - 1) return withinOneEdit(word, needle)
    return withinOneEdit(word.take(n), needle) || (word.length > n && withinOneEdit(word.take(n + 1), needle))
}

private fun withinOneEdit(a: String, b: String): Boolean {
    if (a.length < b.length) return withinOneEdit(b, a)
    if (a.length - b.length > 1) return false
    val i = b.indices.firstOrNull { a[it] != b[it] } ?: return true
    if (a.length > b.length) return a.substring(i + 1) == b.substring(i)
    if (a.substring(i + 1) == b.substring(i + 1)) return true
    return i + 1 < a.length && a[i] == b[i + 1] && a[i + 1] == b[i] && a.substring(i + 2) == b.substring(i + 2)
}

/** Every word of the query appears somewhere in [text], in any order. */
private fun hasAllWords(text: String, needle: String): Boolean {
    val plain = normalizeSearch(text)
    return needle.split(Spaces).all { it in plain }
}

/** Recent vault notes HQ has already sent to the phone, so searching them sends nothing anywhere. */
internal fun noteSearchRows(state: HqState?, locked: Boolean, query: String): List<HqRecentNote> {
    val needle = normalizeSearch(query.trim())
    if (locked || state == null || needle.isEmpty()) return emptyList()
    return state.recentNotes.filter { it.path.isNotBlank() && hasAllWords(noteTitle(it), needle) }
        .take(NOTE_RESULT_LIMIT)
}

internal fun noteTitle(note: HqRecentNote): String =
    note.title.trim().ifEmpty { note.path.substringAfterLast('/').removeSuffix(".md") }

/** Calendar events HQ has already sent to the phone, soonest first. */
internal fun eventSearchRows(state: HqState?, locked: Boolean, query: String, nowMs: Long): List<HqCalendarEvent> {
    val needle = normalizeSearch(query.trim())
    if (locked || state == null || needle.isEmpty()) return emptyList()
    return state.calendarEvents.filter { it.title.isNotBlank() && it.startMs > 0 && !it.over(nowMs) && hasAllWords(it.title, needle) }
        .sortedBy { it.startMs }.take(EVENT_RESULT_LIMIT)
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
        hasAllWords(row.title, needle) || row.taskTitle?.let { hasAllWords(it, needle) } == true
    }
}
