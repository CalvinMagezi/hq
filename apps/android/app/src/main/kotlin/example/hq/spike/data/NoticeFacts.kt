package example.hq.spike.data

import org.json.JSONObject

/**
 * What HQ says a waiting ask is, in words fit for a notice: [label] names the kind of ask and never what is in it,
 * [tier] is `R0` to `R3` (how much allowing it can do), and [wristLine] is the one short plain line HQ built for a watch.
 * [batch] is HQ's word that this one may be approved together with others like it (low risk, nothing to read first).
 * [lockAllow] is HQ's word that Allow once may sit on a locked phone's notice: a plain tool approval of R0 or R1, nothing to read
 * first. HQ checks it again for every answer marked as coming from the lock screen.
 * HQ works all of it out from the call itself, never from words an agent wrote. Null from an HQ that does not send it.
 */
data class NoticeFacts(
    val label: String,
    val tier: String,
    val wristLine: String?,
    val wristApprove: Boolean,
    val batch: Boolean = false,
    val lockAllow: Boolean = false,
) {
    companion object {
        /** The facts in an item's `notice_words`, or null when it has none or has no label to show. */
        fun parse(o: JSONObject?): NoticeFacts? {
            o ?: return null
            val label = o.optString("label", "").trim().ifBlank { return null }
            val wrist = o.optJSONObject("wrist")
            return NoticeFacts(
                label = label,
                tier = o.optString("tier", "R2").takeIf { it in TIERS } ?: "R2",
                wristLine = wrist?.optString("line", "")?.trim()?.ifBlank { null },
                wristApprove = wrist?.optBoolean("approve", false) ?: false,
                batch = o.optBoolean("batch", false),
                lockAllow = o.optJSONObject("lock")?.optBoolean("allow", false) ?: false,
            )
        }

        private val TIERS = setOf("R0", "R1", "R2", "R3")
    }
}
