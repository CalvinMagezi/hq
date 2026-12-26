package example.hq.spike.ui.screenwatch

import org.json.JSONObject

/** A screen HQ or an agent is using now, as `GET /api/screen/activity` says it. */
data class Watched(
    /** What the Screen page is opened on: the computer, or the computer and the phone. */
    val id: String,
    val host: String,
    val phone: String?,
    val who: String,
    val step: String,
    val before: String?,
    /** Where the last click landed, as fractions of the picture. */
    val click: Pair<Float, Float>?,
    val display: Int?,
    /** How long until this is over if nothing else happens. */
    val quietMs: Long,
)

object ScreenWatchLogic {
    /** The phone HQ runs on: its owner is looking at it, so no picture of it is drawn here. */
    const val THIS_PHONE = "this-phone"

    /** The computer HQ itself runs on. */
    const val HERE = "native"

    private const val WIDTH = 800
    private const val QUALITY = 35
    private const val WAIT_MS = 5_000

    /** The latest screen in use, or null when none is. */
    fun parse(json: JSONObject): Watched? {
        val o = json.optJSONArray("screens")?.optJSONObject(0) ?: return null
        val host = o.optString("host")
        if (host.isEmpty()) return null
        val click = o.optJSONArray("click")?.takeIf { it.length() == 2 }?.let { it.optDouble(0).toFloat() to it.optDouble(1).toFloat() }
        return Watched(
            id = o.optString("id", host),
            host = host,
            phone = o.optString("phone").ifEmpty { null },
            who = o.optString("who"),
            step = o.optString("step"),
            before = o.optString("before").ifEmpty { null },
            click = click,
            display = if (o.has("display")) o.optInt("display") else null,
            quietMs = o.optLong("quiet_in_ms"),
        )
    }

    /** One look, always asked the data-saving way. */
    fun look(seen: Watched, since: String?): JSONObject = JSONObject().apply {
        seen.phone?.let { put("phone", it) }
        seen.display?.let { put("display", it) }
        put("max_width", WIDTH)
        put("quality", QUALITY)
        since?.let { put("since", it) }
        put("patches", true)
        put("wait_ms", WAIT_MS)
    }

    /** How long to wait before the next look: the pace the web card keeps when saving data (lib/screenLive.ts). */
    fun gapMs(live: Boolean, unchanged: Boolean, bytes: Int): Long {
        val least = if (live) 600L else if (unchanged) 1_200L else 200L
        return maxOf(least, bytes / 60L)
    }
}
