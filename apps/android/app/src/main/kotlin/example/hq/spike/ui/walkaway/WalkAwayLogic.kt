package example.hq.spike.ui.walkaway

import java.time.Instant
import java.time.ZoneId
import java.time.temporal.ChronoUnit
import org.json.JSONObject

/** What HQ says about walk-away mode: off, or on until [endsAtSecs]. [floor] is the server's list of what still asks. */
data class WalkAwayStatus(
    val active: Boolean = false,
    val endsAtSecs: Long = 0,
    val minutesLeft: Int = 0,
    val floor: List<String> = emptyList(),
    val maxMinutes: Int = MAX_MINUTES,
) {
    companion object {
        /** The server's own limits (`hq_core::walk_away`); the status carries the real ones. */
        const val MAX_MINUTES = 24 * 60
        const val MIN_MINUTES = 5
    }
}

object WalkAwayLogic {
    private const val SECS_PER_MINUTE = 60L
    const val ONE_HOUR = 60
    const val THREE_HOURS = 180
    /** "Until 7 AM" is the morning hour the owner is back. */
    const val MORNING_HOUR = 7

    fun parse(o: JSONObject): WalkAwayStatus {
        val floor = o.optJSONArray("floor")
        return WalkAwayStatus(
            active = o.optBoolean("active", false),
            endsAtSecs = o.optLong("ends_at", 0),
            minutesLeft = o.optInt("minutes_left", 0),
            floor = if (floor == null) emptyList() else (0 until floor.length()).map { floor.getString(it) },
            maxMinutes = o.optInt("max_minutes", WalkAwayStatus.MAX_MINUTES),
        )
    }

    /** What the phone may still say when HQ did not answer: the last word, but never past the end it gave. */
    fun unheard(last: WalkAwayStatus, nowSecs: Long): WalkAwayStatus = when {
        !last.active || last.endsAtSecs <= 0 -> last
        nowSecs >= last.endsAtSecs -> last.copy(active = false, minutesLeft = 0)
        else -> last.copy(minutesLeft = ((last.endsAtSecs - nowSecs + SECS_PER_MINUTE - 1) / SECS_PER_MINUTE).toInt())
    }

    /** Minutes from [now] to the next [hour]:00 in [zone]; a morning that is under five minutes away means tomorrow's. */
    fun minutesUntil(hour: Int, now: Instant, zone: ZoneId): Int {
        val local = now.atZone(zone)
        var at = local.truncatedTo(ChronoUnit.DAYS).plusHours(hour.toLong())
        if (ChronoUnit.MINUTES.between(local, at) < WalkAwayStatus.MIN_MINUTES) at = at.plusDays(1)
        return ChronoUnit.MINUTES.between(local, at).toInt()
    }

    /** A request inside the server's limits. */
    fun clamp(minutes: Int, max: Int = WalkAwayStatus.MAX_MINUTES): Int = minutes.coerceIn(WalkAwayStatus.MIN_MINUTES, max)

    /** Whole hours and the minutes after them, for "2 h 10 min left". */
    fun hoursAndMinutes(minutesLeft: Int): Pair<Int, Int> = (minutesLeft.coerceAtLeast(0) / 60) to (minutesLeft.coerceAtLeast(0) % 60)
}
