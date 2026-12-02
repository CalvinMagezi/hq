package example.hq.spike.data

import org.json.JSONObject

// The two reads the Vault home needs from the chats: the messages the owner starred, and one message in full.

/** A starred message as the Shelf lists it: the start of its text, who wrote it, and where it sits. */
data class SavedMessage(val threadId: String, val messageId: String, val byYou: Boolean, val preview: String, val createdAt: String)

/** Newest first, at most [limit]. A Private chat is in the list only while the app lock is open, as on the web. */
suspend fun HqClient.savedMessages(limit: Int = SAVED_LIMIT): List<SavedMessage> = send(authed("/api/shelf?kind=saved&limit=$limit").build()) { body ->
    JSONObject(body).optJSONArray("items").objects().map {
        SavedMessage(it.optString("thread_id"), it.optString("message_id"), it.optString("by") == "you", it.optString("name"), it.optString("created_at"))
    }.filter { it.threadId.isNotBlank() && it.messageId.isNotBlank() }
}

/** The whole text of one message, or null when it is gone (a rewound chat). Uses the window route with no neighbours. */
suspend fun HqClient.messageText(threadId: String, messageId: String): String? = try {
    send(authed("/api/threads/${enc(threadId)}/window?message=${enc(messageId)}&before=0&after=0").build()) { body ->
        JSONObject(body).optJSONArray("messages").objects().map(StoredMessage::from).firstOrNull { it.id == messageId }?.content
    }
} catch (e: HqUnavailable) {
    if (e.status == HqClient.HTTP_NOT_FOUND) null else throw e
}

private fun enc(s: String) = java.net.URLEncoder.encode(s, "UTF-8")

private const val SAVED_LIMIT = 60
