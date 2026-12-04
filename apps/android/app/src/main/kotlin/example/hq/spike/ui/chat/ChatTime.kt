package example.hq.spike.ui.chat

import java.time.Duration
import java.time.Instant
import java.time.ZoneId

/** Time words for the chats sheet. */
object ChatTime {
    fun group(updatedAt: String, now: Instant = Instant.now(), zone: ZoneId = ZoneId.systemDefault()): Group {
        val day = parse(updatedAt)?.atZone(zone)?.toLocalDate() ?: return Group.Older
        val today = now.atZone(zone).toLocalDate()
        return when {
            day == today -> Group.Today
            day == today.minusDays(1) -> Group.Yesterday
            day.isAfter(today.minusDays(WEEK_DAYS)) -> Group.Week
            else -> Group.Older
        }
    }

    fun age(updatedAt: String, now: Instant = Instant.now()): String {
        val then = parse(updatedAt) ?: return ""
        val minutes = Duration.between(then, now).toMinutes()
        return when {
            minutes < 1 -> "now"
            minutes < MINUTES_PER_HOUR -> "${minutes}m ago"
            else -> "${minutes / MINUTES_PER_HOUR}h ago"
        }
    }

    /** "just now", "3m ago", "2h ago", "yesterday", "4d ago"; blank when the time is not known. */
    fun since(at: String, now: Instant = Instant.now(), zone: ZoneId = ZoneId.systemDefault()): String {
        val then = parse(at) ?: return ""
        val minutes = Duration.between(then, now).toMinutes()
        return when {
            minutes < 1 -> "just now"
            minutes < MINUTES_PER_HOUR -> "${minutes}m ago"
            minutes < MINUTES_PER_HOUR * HOURS_PER_DAY -> "${minutes / MINUTES_PER_HOUR}h ago"
            then.atZone(zone).toLocalDate() == now.atZone(zone).toLocalDate().minusDays(1) -> "yesterday"
            else -> "${minutes / (MINUTES_PER_HOUR * HOURS_PER_DAY)}d ago"
        }
    }

    /** How long ago, for the status line: "<1m", "3m", "2h", "5d". */
    fun short(sinceMillis: Long, nowMillis: Long): String {
        val minutes = Duration.ofMillis((nowMillis - sinceMillis).coerceAtLeast(0)).toMinutes()
        return when {
            minutes < 1 -> "<1m"
            minutes < MINUTES_PER_HOUR -> "${minutes}m"
            minutes < MINUTES_PER_HOUR * HOURS_PER_DAY -> "${minutes / MINUTES_PER_HOUR}h"
            else -> "${minutes / (MINUTES_PER_HOUR * HOURS_PER_DAY)}d"
        }
    }

    /** The time of day a message was saved, as 14:28; blank when the time is not known. */
    fun clock(at: String, zone: ZoneId = ZoneId.systemDefault()): String =
        parse(at)?.atZone(zone)?.toLocalTime()?.format(java.time.format.DateTimeFormatter.ofPattern("HH:mm")).orEmpty()

    /** hq writes `+00:00`, not `Z`; Instant.parse takes only `Z` before Android 14, so the offset form is read instead. */
    private fun parse(value: String): Instant? = example.hq.spike.data.Instants.parse(value)

    private const val WEEK_DAYS = 7L
    private const val MINUTES_PER_HOUR = 60L
    private const val HOURS_PER_DAY = 24L
}
