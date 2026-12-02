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
) {
    val text: String get() = snippet.joinToString("") { it.text }
}

/** [partial]: no message held every word typed, so the hits hold some of them. */
data class MessageSearch(val hits: List<MessageHit>, val partial: Boolean = false)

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
    )

    fun search(body: String): MessageSearch {
        val o = JSONObject(body)
        return MessageSearch(o.optJSONArray("messages").objects().map(::hit), o.optBoolean("partial", false))
    }

    fun window(body: String): MessageWindow {
        val o = JSONObject(body)
        return MessageWindow(o.optJSONArray("messages").objects().map(StoredMessage::from), o.optBoolean("has_older", false), o.optBoolean("has_newer", false))
    }
}

/** Searches what was said, in the main chat and the earlier ones. The last word may be unfinished. Needs HQ: nothing is kept on the phone. */
suspend fun HqClient.searchMessages(query: String, limit: Int = 30): MessageSearch =
    send(authed("/api/threads/search?q=${java.net.URLEncoder.encode(query, "UTF-8")}&limit=$limit").build(), parse = MessageSearchWire::search)

/** [before] older and [after] newer neighbours of one message, oldest first. A 404 means the message is gone, a 423 that its chat is Private and locked. */
suspend fun HqClient.messageWindow(threadId: String, messageId: String, before: Int, after: Int): MessageWindow =
    send(authed("/api/threads/$threadId/window?message=${java.net.URLEncoder.encode(messageId, "UTF-8")}&before=$before&after=$after").build(), parse = MessageSearchWire::window)
