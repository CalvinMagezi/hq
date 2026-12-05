package example.hq.spike.ui.chat

import example.hq.spike.data.Instants
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.TextStyle
import java.time.temporal.ChronoUnit
import java.util.Locale

/** The small wordings of the topic rows that depend on a clock. The sentences are passed in from resources, so this stays plain and testable. */
object TopicWords {
    /** "Today", "Yesterday", the weekday for the last week, else "12 November". Blank when the time is unreadable. */
    fun dayLabel(at: String, now: Instant, zone: ZoneId, today: String, yesterday: String, locale: Locale = Locale.getDefault()): String {
        val day = Instants.parse(at)?.atZone(zone)?.toLocalDate() ?: return ""
        val here = now.atZone(zone).toLocalDate()
        return when {
            day == here -> today
            day == here.minusDays(1) -> yesterday
            ChronoUnit.DAYS.between(day, here) in 1..6 -> day.dayOfWeek.getDisplayName(TextStyle.FULL, locale)
            else -> DateTimeFormatter.ofPattern("d MMMM", locale).format(day)
        }
    }

    /** The part of a day for a time today, the short weekday for an earlier day. */
    fun dayPart(at: String, now: Instant, zone: ZoneId, morning: String, midday: String, afternoon: String, evening: String, locale: Locale = Locale.getDefault()): String {
        val time = Instants.parse(at)?.atZone(zone) ?: return ""
        if (time.toLocalDate() != now.atZone(zone).toLocalDate()) return time.dayOfWeek.getDisplayName(TextStyle.SHORT, locale)
        return when {
            time.hour < 12 -> morning
            time.hour < 15 -> midday
            time.hour < 18 -> afternoon
            else -> evening
        }
    }

    /** "19 November": a day without the year. Blank when the time is unreadable. */
    fun longDate(at: String, zone: ZoneId = ZoneId.systemDefault(), locale: Locale = Locale.getDefault()): String =
        Instants.parse(at)?.atZone(zone)?.toLocalDate()?.let { DateTimeFormatter.ofPattern("d MMMM", locale).format(it) }.orEmpty()

    /** "19 Nov": a short date, for a search result. */
    fun shortDate(at: String, zone: ZoneId = ZoneId.systemDefault(), locale: Locale = Locale.getDefault()): String =
        Instants.parse(at)?.atZone(zone)?.toLocalDate()?.let { DateTimeFormatter.ofPattern("d MMM", locale).format(it) }.orEmpty()

    /** Whether [at] is on a day before today: the "scrolled back" label shows only then. */
    fun isEarlierDay(at: String, now: Instant, zone: ZoneId): Boolean {
        val day = Instants.parse(at)?.atZone(zone)?.toLocalDate() ?: return false
        return day.isBefore(now.atZone(zone).toLocalDate())
    }

    /** The time an item of the list stands at, for the "scrolled back" label. */
    fun timeOf(item: ChatItem): String? = when (item) {
        is ChatItem.Bubble -> item.message.createdAt
        is ChatItem.Work -> item.messages.lastOrNull()?.createdAt
        is ChatItem.Topic -> TopicItems.at(item.item)
        is ChatItem.Day -> item.at
        is ChatItem.Fold -> null
    }?.takeIf { it.isNotBlank() }
}
