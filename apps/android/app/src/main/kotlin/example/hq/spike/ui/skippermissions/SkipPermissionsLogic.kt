package example.hq.spike.ui.skippermissions

import java.time.Instant
import java.time.ZoneId
import java.time.temporal.ChronoUnit
import org.json.JSONObject

/** What HQ says about Skip permissions. [endsAtSecs] is null while it has no timer. [stillWaits] is the server's list of what waits even then. */
data class SkipPermissionsStatus(
    val active: Boolean = false,
    val endsAtSecs: Long? = null,
    val ran: Int = 0,
    val stillWaits: List<String> = emptyList(),
)

object SkipPermissionsLogic {
    const val ONE_HOUR = 60
    const val THREE_HOURS = 180
    /** "Until 7 AM" is the morning hour the owner is back. */
    const val MORNING_HOUR = 7
    /** The server's shortest timer (`skip_permissions_api.rs`); it checks again. */
    private const val MIN_MINUTES = 5

    fun parse(o: JSONObject): SkipPermissionsStatus {
        val waits = o.optJSONArray("still_waits")
        return SkipPermissionsStatus(
            active = o.optBoolean("active", false),
            endsAtSecs = o.optLong("ends_at", 0).takeIf { it > 0 },
            ran = o.optInt("ran", 0),
            stillWaits = if (waits == null) emptyList() else (0 until waits.length()).map { waits.getString(it) },
        )
    }

    /** What the phone may still say when HQ did not answer: the last word, but never past the end it gave. */
    fun unheard(last: SkipPermissionsStatus, nowSecs: Long): SkipPermissionsStatus {
        val end = last.endsAtSecs ?: return last
        return if (last.active && nowSecs >= end) last.copy(active = false, endsAtSecs = null) else last
    }

    /** Minutes from [now] to the next [hour]:00 in [zone]; a morning that is under five minutes away means tomorrow's. */
    fun minutesUntil(hour: Int, now: Instant, zone: ZoneId): Int {
        val local = now.atZone(zone)
        var at = local.truncatedTo(ChronoUnit.DAYS).plusHours(hour.toLong())
        if (ChronoUnit.MINUTES.between(local, at) < MIN_MINUTES) at = at.plusDays(1)
        return ChronoUnit.MINUTES.between(local, at).toInt()
    }
}
