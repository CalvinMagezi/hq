package example.hq.spike.data

import org.json.JSONObject

// What is left of each coding agent's allowance: `GET /api/lane-quotas`, the same readings `hq quota` prints.

/** One allowance window of a lane. The server decides warn, block, expired and pace; the phone only reads them. */
data class LaneWindow(
    val label: String,
    /** Null when the source does not say; never read as zero. */
    val usedPercent: Double?,
    /** ISO time the window resets, or null. */
    val resetsAt: String?,
    val warn: Boolean,
    val block: Boolean,
    val expired: Boolean,
    /** Used percent at the reset if use goes on at this rate, when the server worked it out and it is past the pace line. */
    val overPaceProjected: Double?,
    /** Human text for what is left, when the source gives one (`75 of 300 left`, `100% left`, `$87 left`). Null when absent. */
    val remaining: String? = null,
)

/** One lane on one computer and account. */
data class LaneReading(
    val lane: String,
    val windows: List<LaneWindow>,
    /** `live`, `stale` or `unknown`. */
    val confidence: String,
    val reason: String?,
    val ageSeconds: Long,
)

data class LaneReport(val enabled: Boolean, val lanes: List<LaneReading>)

fun parseLaneReport(text: String): LaneReport {
    val root = JSONObject(text)
    val lanes = root.optJSONArray("lanes").objectsLenient().mapNotNull { l ->
        val lane = l.optStringOrNull("lane") ?: return@mapNotNull null
        val windows = l.optJSONArray("windows").objectsLenient().map { w ->
            val pace = w.optJSONObject("pace")
            LaneWindow(
                label = w.optString("label"),
                usedPercent = if (w.isNull("used_percent")) null else w.optDouble("used_percent"),
                resetsAt = w.optStringOrNull("resets_at"),
                warn = w.optBoolean("warn"),
                block = w.optBoolean("block"),
                expired = w.optBoolean("expired"),
                overPaceProjected = pace?.takeIf { it.optString("status") != "on_pace" }?.optDouble("projected_percent"),
                remaining = w.optStringOrNull("remaining")?.trim()?.takeIf { it.isNotEmpty() },
            )
        }
        LaneReading(lane, windows, l.optString("confidence", "unknown"), l.optStringOrNull("reason"), l.optLong("age_seconds"))
    }
    return LaneReport(root.optBoolean("enabled", true), lanes)
}

/** Asked at most about once a minute by the Helpers place; the server answers from its stored readings, so this is cheap. */
suspend fun HqClient.laneQuotas(): LaneReport = send(authed("/api/lane-quotas").build()) { parseLaneReport(it) }
