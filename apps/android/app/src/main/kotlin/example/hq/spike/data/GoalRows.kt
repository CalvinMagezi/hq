package example.hq.spike.data

import org.json.JSONObject

/** One goal as the Work screen lists it (`GET /api/goals`). */
data class GoalRow(
    val id: String,
    val title: String,
    val state: String,
    /** How far along: the count of its one done line, or the done lines that pass out of all of them. */
    val done: Int,
    val total: Int,
    /** A card of this goal waits for the owner. */
    val waiting: Boolean,
    /** What is happening on it this minute (`now.kind`), empty from an HQ that does not say. */
    val now: String = "",
) {
    companion object {
        /** The states listed, in order. Ideas, met and dropped goals are on the Goals page only. */
        private val SHOWN = listOf("waiting_on_owner", "active", "ready", "waiting_outside", "paused")

        fun list(text: String): List<GoalRow> {
            val goals = JSONObject(text).getJSONArray("goals")
            return (0 until goals.length()).mapNotNull { from(goals.getJSONObject(it)) }
                .sortedWith(compareBy({ !it.waiting }, { SHOWN.indexOf(it.state) }))
        }

        private fun from(o: JSONObject): GoalRow? {
            val id = o.optString("id").ifEmpty { return null }
            val state = o.optString("state")
            if (state !in SHOWN) return null
            val lines = o.optJSONArray("lines")
            val all = (0 until (lines?.length() ?: 0)).mapNotNull { lines?.optJSONObject(it) }
            val one = all.singleOrNull()
            return GoalRow(
                id = id, title = o.optString("title").ifEmpty { id }, state = state,
                done = one?.optInt("value") ?: all.count { it.optBoolean("passed") },
                total = one?.optInt("target") ?: all.size,
                waiting = state == "waiting_on_owner" || (o.optJSONArray("waiting_on_you")?.length() ?: 0) > 0,
                now = o.optJSONObject("now")?.optString("kind").orEmpty(),
            )
        }
    }
}

suspend fun HqClient.goals(): List<GoalRow> = send(authed("/api/goals").build()) { GoalRow.list(it) }
