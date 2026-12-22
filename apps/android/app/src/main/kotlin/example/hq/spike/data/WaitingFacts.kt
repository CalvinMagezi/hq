package example.hq.spike.data

import org.json.JSONObject

/**
 * What HQ says about an item that waits for the owner (`waiting` on the item), decided once on the server for every
 * screen: its [kind], whether a closed card may carry the yes ([quick]), and the message an approval would send. Null
 * on an item that waits for nothing and from an older HQ, and then each screen keeps the rule it had.
 */
data class WaitingFacts(
    val kind: String,
    val quick: Boolean,
    val quoteTo: String? = null,
    val quoteLines: List<String> = emptyList(),
    val quoteMore: Boolean = false,
    /** Work is held until the owner answers, so it raises the tray on whatever screen they are on. */
    val blocks: Boolean = false,
) {
    companion object {
        const val HELPER_PROMPT = "helper_prompt"

        fun parse(o: JSONObject?): WaitingFacts? {
            val kind = o?.optString("kind", "")?.ifBlank { null } ?: return null
            val quote = o.optJSONObject("quote")
            return WaitingFacts(
                kind, o.optBoolean("quick", false), quote?.optStringOrNull("to"),
                quote?.optJSONArray("lines").strings(), quote?.optBoolean("more", false) == true, o.optBoolean("blocks", false),
            )
        }
    }
}
