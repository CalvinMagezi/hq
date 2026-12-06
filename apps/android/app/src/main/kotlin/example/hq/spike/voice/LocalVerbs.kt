package example.hq.spike.voice

import java.time.LocalDateTime
import java.time.temporal.ChronoUnit
import java.util.Locale

/** The three things the sheet can do by itself when HQ's AI cannot be reached: save a note, add a task, set a reminder. */
sealed interface LocalVerb {
    data class Note(val text: String) : LocalVerb
    data class Task(val title: String) : LocalVerb
    data class Remind(val title: String, val at: LocalDateTime) : LocalVerb
}

/**
 * Reads a spoken question as one of the three verbs, or as nothing. It is deliberately narrow: a note and a task need an explicit
 * opener ("make a note", "task:"), and a reminder needs a time it can read exactly. Anything else is left for HQ, because a wrong
 * guess that saves the wrong thing is worse than a question that waits. The caller always shows what was done, with its time.
 */
object LocalVerbs {
    private val OPTIONS = setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL)

    private val NOTE = Regex(
        """^(?:please\s+)?(?:(?:make|take|save|add|write)\s+(?:a\s+)?note\b(?:\s+to\s+self)?(?:\s+(?:that|of|about))?[\s:,\-]*|note\s+to\s+self\b[\s:,\-]*|note(?:\s+that\b|\s*[:,])[\s:,\-]*)(.+)$""",
        OPTIONS,
    )
    private val TASK = Regex(
        """^(?:please\s+)?(?:(?:add|make|create)\s+(?:a\s+|an\s+)?(?:new\s+)?(?:task|to-?do)\b(?:\s+to\b)?[\s:,\-]*|(?:new\s+)?(?:task|to-?do)\s*[:,]\s*)(.+)$""",
        OPTIONS,
    )
    private val REMIND = Regex("""^(?:please\s+)?remind\s+me\b[\s,]*(.+)$""", OPTIONS)

    private val RELATIVE = Regex(
        """\bin\s+(\d{1,3}|an?|one|two|three|four|five|ten|fifteen|twenty|thirty|forty[-\s]five|half\s+an)\s+(minutes?|mins?|hours?|hrs?|days?)\b""",
        RegexOption.IGNORE_CASE,
    )
    private val CLOCK = Regex("""\bat\s+(\d{1,2})(?::(\d{2}))?(?!\d)\s*(a\.?m\.?|p\.?m\.?)?""", RegexOption.IGNORE_CASE)
    private val DAY = Regex("""\b(today|tomorrow|tonight)\b""", RegexOption.IGNORE_CASE)
    private val LEAD = Regex("""^(?:to|that|about)\s+""", RegexOption.IGNORE_CASE)

    private val WORDS = mapOf(
        "a" to 1, "an" to 1, "one" to 1, "two" to 2, "three" to 3, "four" to 4, "five" to 5, "ten" to 10,
        "fifteen" to 15, "twenty" to 20, "thirty" to 30, "forty five" to 45,
    )

    fun parse(spoken: String, now: LocalDateTime): LocalVerb? {
        val text = spoken.trim().trimEnd('.', '!', '?').trim()
        NOTE.find(text)?.let { m -> return clean(m.groupValues[1])?.let { LocalVerb.Note(it) } }
        TASK.find(text)?.let { m -> return clean(m.groupValues[1])?.let { LocalVerb.Task(it) } }
        REMIND.find(text)?.let { m -> return remind(m.groupValues[1], now) }
        return null
    }

    private fun clean(raw: String): String? = raw.trim().trim(',', ':', '-', ' ').takeIf { it.isNotEmpty() }?.replaceFirstChar { it.titlecase(Locale.ROOT) }

    private fun remind(rest: String, now: LocalDateTime): LocalVerb.Remind? {
        val relative = RELATIVE.find(rest)
        val clock = CLOCK.find(rest)
        // Two times in one sentence is a sentence this cannot read for certain.
        if ((relative == null) == (clock == null)) return null
        val day = DAY.find(rest)?.value?.lowercase(Locale.ROOT)
        val at = if (relative != null) after(relative, now) else at(clock!!, day, now)
        val phrase = (relative ?: clock!!).value
        val title = clean(rest.replaceFirst(phrase, " ").replaceFirst(DAY, " ").replace(Regex("\\s+"), " ").trim().replace(LEAD, "").trim()) ?: return null
        return at?.let { LocalVerb.Remind(title, it) }
    }

    private fun after(m: MatchResult, now: LocalDateTime): LocalDateTime? {
        val said = m.groupValues[1].lowercase(Locale.ROOT).replace('-', ' ').replace(Regex("\\s+"), " ")
        val unit = m.groupValues[2].lowercase(Locale.ROOT)
        val start = now.truncatedTo(ChronoUnit.MINUTES)
        if (said == "half an") return if (unit.startsWith("h")) start.plusMinutes(30) else null
        val n = said.toIntOrNull() ?: WORDS[said] ?: return null
        return when {
            unit.startsWith("m") -> start.plusMinutes(n.toLong())
            unit.startsWith("h") -> start.plusHours(n.toLong())
            else -> start.plusDays(n.toLong())
        }
    }

    private fun at(m: MatchResult, day: String?, now: LocalDateTime): LocalDateTime? {
        val hour = m.groupValues[1].toInt()
        val minute = m.groupValues[2].ifEmpty { "0" }.toInt()
        if (minute > 59) return null
        val mark = m.groupValues[3].lowercase(Locale.ROOT).firstOrNull()
        val hours = when {
            mark != null -> if (hour !in 1..12) return null else listOf(hour % 12 + if (mark == 'p') 12 else 0)
            hour in 13..23 || hour == 0 -> listOf(hour)
            hour in 1..12 -> if (day == "tonight") listOf(hour % 12 + 12) else listOf(hour % 12, hour % 12 + 12)
            else -> return null
        }
        val today = now.toLocalDate()
        val base = if (day == "tomorrow") today.plusDays(1) else today
        hours.map { base.atTime(it, minute) }.filter { it.isAfter(now) }.minByOrNull { second(it) }?.let { return it }
        // Passed today with no day named: the next one is tomorrow. A day that was named and has gone is not guessed at.
        if (day != null) return null
        return hours.map { today.plusDays(1).atTime(it, minute) }.minByOrNull { second(it) }
    }

    /** A sortable number for a time of day (java's local date-times do not compare to themselves in Kotlin's eyes). */
    private fun second(t: LocalDateTime): Long = t.toEpochSecond(java.time.ZoneOffset.UTC)
}
