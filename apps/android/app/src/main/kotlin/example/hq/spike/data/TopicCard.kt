package example.hq.spike.data

import java.net.URLEncoder
import org.json.JSONArray
import org.json.JSONObject

/**
 * The card under a reply in the main chat that passed work to a topic, or offers to (`meta.topic_cards`, contract section 11).
 * [prompt] is what was sent, or what a tap would send. [topic] is null on an offer to start a topic that does not exist yet.
 */
data class TopicCard(val offer: Boolean, val topic: TopicRef?, val name: String, val prompt: String, val answer: Answer? = null) {
    enum class Answer { Taken, Declined }

    companion object {
        /** Every entry keeps its place, a bad or unknown one as null: an answer names a card by its place in HQ's own list. */
        fun listFrom(a: JSONArray?): List<TopicCard?> = if (a == null) emptyList() else (0 until a.length()).map { from(a.optJSONObject(it)) }

        private fun from(o: JSONObject?): TopicCard? {
            val kind = o?.optString("kind")
            val name = o?.optString("name", "")?.trim().orEmpty()
            if (o == null || name.isEmpty() || (kind != "offer" && kind != "sent")) return null
            val answer = when (o.optString("answer")) { "taken" -> Answer.Taken; "declined" -> Answer.Declined; else -> null }
            return TopicCard(kind == "offer", TopicRef.from(o.optJSONObject("topic")), name, o.optString("prompt", "").trim(), answer)
        }
    }
}

/** The owner's answer to an offer: send it, or not now. The topic it went to, or null for "not now". HQ sends the words it saved, not ours. */
suspend fun HqClient.answerTopicCard(messageId: String, index: Int, take: Boolean): TopicRef? =
    TopicRef.from(postJson("/api/topics/cards/${URLEncoder.encode(messageId, "UTF-8")}", JSONObject().put("index", index).put("take", take)).optJSONObject("topic"))
