package example.hq.spike.data

import org.json.JSONObject

// The learned approval rules ("always allow this here"): the owner's list and its Remove. HQ makes a rule only from the owner's own
// answer on a card (`approve_rule`); nothing here can make one.

/** One live rule. Times are epoch seconds; [lastUsedAt] is null for a rule never used. */
data class LearnedRule(val id: Long, val destination: String, val createdAt: Long, val lastUsedAt: Long?, val expiresAt: Long)

/**
 * The rules in a `GET /api/approval-rules` body, or null when the body is not that list. A body without a `rules` array, or a row
 * without an id or destination, is a failed read: it must never be shown as "no rules".
 */
internal fun learnedRules(body: JSONObject): List<LearnedRule>? {
    val rows = body.optJSONArray("rules") ?: return null
    val out = ArrayList<LearnedRule>(rows.length())
    for (i in 0 until rows.length()) {
        val r = rows.optJSONObject(i) ?: return null
        if (!r.has("id") || r.isNull("id")) return null
        val destination = if (r.isNull("destination")) "" else r.optString("destination", "").trim()
        if (destination.isEmpty()) return null
        out += LearnedRule(
            r.optLong("id"), destination, r.optLong("created_at", 0),
            if (r.isNull("last_used_at")) null else r.optLong("last_used_at"), r.optLong("expires_at", 0),
        )
    }
    return out
}

/** The live rules; throws [HqUnavailable] when HQ cannot be reached or answers something that is not the list. */
suspend fun HqClient.approvalRules(): List<LearnedRule> =
    learnedRules(json("/api/approval-rules")) ?: throw HqUnavailable("HQ sent a rules list the app could not read")

/** Removes one rule; the next such push asks again. Throws [HqUnavailable] on any failure (a 404 means it was already gone). */
suspend fun HqClient.removeApprovalRule(id: Long) { deleteAt("/api/approval-rules/$id") }
