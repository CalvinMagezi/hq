package example.hq.spike.data

import org.json.JSONObject

/** A run of a result's text, marked when it is a word the search matched. */
data class SnippetPart(val text: String, val matched: Boolean)

/**
 * One message found by searching what was said. HQ sends a short marked snippet, never the whole message, so thirty rows of
 * long replies do not cross the network. [inMain] is false for a message in an earlier chat.
 */
data class MessageHit(
    val messageId: String,
    val threadId: String,
    val threadTitle: String,
    val inMain: Boolean,
    /** `user` or `assistant`. */
    val role: String,
    val createdAt: String,
    /** Where it was written: `android`, `web`, `telegram` and so on; blank from an older HQ. */
    val recordedVia: String,
    /** The summary this message was folded into: it is still found, and the row says so. */
    val folded: Boolean,
    val snippet: List<SnippetPart>,
    /** The topic it is filed in, while topics are on; null for a loose message. */
    val topic: TopicRef? = null,
) {
    val text: String get() = snippet.joinToString("") { it.text }
}

/** A topic found by what it holds or what it is called (docs/TOPICS_CONTRACT.md section 8). [matches] is 0 when only its name matched. */
data class TopicHit(val topic: TopicRef, val settled: Boolean, val messageCount: Int, val matches: Int, val lastActivityAt: String, val settledAt: String?)

/** [partial]: no message held every word typed, so the hits hold some of them. [topics] is empty while topics are off. */
data class MessageSearch(val hits: List<MessageHit>, val partial: Boolean = false, val topics: List<TopicHit> = emptyList())

/** A stretch of a chat around one message. */
data class MessageWindow(val messages: List<StoredMessage>, val hasOlder: Boolean, val hasNewer: Boolean)

internal object MessageSearchWire {
    fun hit(o: JSONObject): MessageHit = MessageHit(
        messageId = o.getString("message_id"),
        threadId = o.optString("thread_id", ""),
        threadTitle = o.optString("thread_title", ""),
        inMain = o.optBoolean("in_main", false),
        role = o.optString("role", ""),
        createdAt = o.optString("created_at", ""),
        recordedVia = o.optString("recorded_via", ""),
        folded = o.optStringOrNull("folded_into") != null,
        snippet = o.optJSONArray("snippet").objects().map { SnippetPart(it.optString("text", ""), it.optBoolean("match", false)) },
        topic = TopicRef.from(o.optJSONObject("topic")),
    )

    fun topicHit(o: JSONObject): TopicHit? {
        val ref = TopicRef.from(o.optJSONObject("topic")) ?: return null
        return TopicHit(ref, o.optString("state", "open") == "settled", o.optInt("message_count", 0), o.optInt("match_count", 0), o.optString("last_activity_at", ""), o.optStringOrNull("settled_at"))
    }

    fun search(body: String): MessageSearch {
        val o = JSONObject(body)
        return MessageSearch(o.optJSONArray("messages").objects().map(::hit), o.optBoolean("partial", false), o.optJSONArray("topics").objectsLenient().mapNotNull(::topicHit))
    }

    fun window(body: String): MessageWindow {
        val o = JSONObject(body)
        return MessageWindow(o.optJSONArray("messages").objects().map(StoredMessage::from), o.optBoolean("has_older", false), o.optBoolean("has_newer", false))
    }
}

/**
 * Searches what was said, in the main chat and the earlier ones. The last word may be unfinished. Needs HQ: nothing is kept on the phone.
 * [topic] (an id or a tag) keeps only the messages filed in that topic; a `#tag` inside [query] does the same. [inTopics] keeps those of any topic.
 */
suspend fun HqClient.searchMessages(query: String, limit: Int = 30, topic: String? = null, inTopics: Boolean = false): MessageSearch =
    send(authed("/api/threads/search?q=${java.net.URLEncoder.encode(query, "UTF-8")}&limit=$limit" + (topic?.let { "&topic=${java.net.URLEncoder.encode(it, "UTF-8")}" } ?: "") + (if (inTopics) "&in_topics=1" else "")).build(), parse = MessageSearchWire::search)

/** [before] older and [after] newer neighbours of one message, oldest first. A 404 means the message is gone, a 423 that its chat is Private and locked. */
suspend fun HqClient.messageWindow(threadId: String, messageId: String, before: Int, after: Int): MessageWindow =
    send(authed("/api/threads/$threadId/window?message=${java.net.URLEncoder.encode(messageId, "UTF-8")}&before=$before&after=$after").build(), parse = MessageSearchWire::window)
