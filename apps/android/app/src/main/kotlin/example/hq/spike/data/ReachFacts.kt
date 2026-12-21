package example.hq.spike.data

import org.json.JSONObject

/**
 * What HQ says each place may offer for one waiting approval (`reach` on the item), decided once on the server:
 * `allow` (Decline and Allow once), `decline` (Decline, and Open for the rest) or `open` (Open only). [line] is HQ's
 * plain line of the whole request, for the places that have room to show it. Null from an HQ that does not send it,
 * and then each screen keeps the rule it had.
 */
data class ReachFacts(val places: Map<String, String>, val line: String?) {
    /** The word for [place]; a place HQ did not name is Open, the one answer that allows nothing. */
    fun at(place: String): String = places[place] ?: OPEN

    companion object {
        const val ALLOW = "allow"
        const val DECLINE = "decline"
        const val OPEN = "open"
        const val APP = "app"
        const val HOME = "home"
        const val SHADE = "shade"
        const val LOCK = "lock"
        const val WRIST = "wrist"
        private val WORDS = setOf(ALLOW, DECLINE, OPEN)

        fun parse(o: JSONObject?): ReachFacts? {
            val places = o?.optJSONObject("places") ?: return null
            val known = places.keys().asSequence().mapNotNull { k -> places.optString(k).takeIf { it in WORDS }?.let { k to it } }.toMap()
            if (known.isEmpty()) return null
            return ReachFacts(known, o.optString("line", "").trim().ifBlank { null })
        }
    }
}
