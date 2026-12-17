package example.hq.spike.data

import org.json.JSONArray
import org.json.JSONObject

/** The advisor's overall read, from `verdict` on an `advisor_end` frame and in `meta.advice`. */
enum class AdviceVerdict {
    LooksSolid, Concerns, Rethink;

    companion object {
        /** An unknown word reads as [Concerns]: the chip still shows, and it never claims more comfort than the advisor gave. */
        fun of(word: String?): AdviceVerdict = when (word) {
            "looks_solid" -> LooksSolid
            "rethink" -> Rethink
            else -> Concerns
        }
    }
}

/** One finished second opinion: a live `advisor_end` frame, or one row of the saved `meta.advice`. Both carry the same fields. */
data class Advice(
    val callId: String,
    val advisor: String,
    val family: String,
    val lens: String,
    val verdict: AdviceVerdict,
    val headline: String,
    val points: List<String>,
    val blindSpots: List<String>,
    val durationMs: Long,
) {
    companion object {
        fun from(o: JSONObject): Advice? {
            val callId = o.optStringOrNull("call_id")?.takeIf { it.isNotEmpty() } ?: return null
            return Advice(
                callId = callId,
                advisor = o.optStringOrNull("advisor") ?: "",
                family = o.optStringOrNull("family") ?: "",
                lens = o.optStringOrNull("lens") ?: "",
                verdict = AdviceVerdict.of(o.optStringOrNull("verdict")),
                headline = o.optStringOrNull("headline") ?: "",
                points = o.optJSONArray("points").texts(),
                blindSpots = o.optJSONArray("blind_spots").texts(),
                durationMs = o.optLong("duration_ms", 0).coerceAtLeast(0),
            )
        }

        /** The rows of `meta.advice`; a row that is not an object with a call id is dropped. */
        fun listFrom(a: JSONArray?): List<Advice> =
            if (a == null) emptyList() else (0 until a.length()).mapNotNull { i -> a.optJSONObject(i)?.let(::from) }

        private fun JSONArray?.texts(): List<String> =
            if (this == null) emptyList() else (0 until length()).mapNotNull { i -> (opt(i) as? String)?.trim()?.takeIf { it.isNotEmpty() } }
    }
}

/** An advisor that has been asked and has not answered yet (`advisor_start`). */
data class AdviceRunning(val callId: String, val advisor: String, val family: String, val lens: String)
