package example.hq.spike.data

import java.net.URLEncoder
import org.json.JSONArray
import org.json.JSONObject

private fun enc(s: String): String = URLEncoder.encode(s, "UTF-8")

/** The cursor part of a list request: at most one of the three is set. */
private fun cursorQuery(limit: Int, before: String?, after: String?, around: String?): String =
    "limit=$limit" + (before?.let { "&before=${enc(it)}" } ?: "") + (after?.let { "&after=${enc(it)}" } ?: "") + (around?.let { "&around=${enc(it)}" } ?: "")

/**
 * Asks once per connection whether this HQ has topics. Null means the route is not there (a 404): an old HQ, so no topic UI.
 * Any other failure throws, so the caller keeps what it knew and asks again later instead of hiding topics for good.
 */
suspend fun HqClient.topicsConfig(): TopicsConfig? = try {
    send(authed("/api/topics/config").build(), parse = TopicsWire::config)
} catch (e: HqUnavailable) {
    if (e.status == 404) null else throw e
}

/** The owner's switch. Refused with 403 `owner_only` for any other caller. */
suspend fun HqClient.setTopicsEnabled(enabled: Boolean): TopicsConfig =
    TopicsConfig.from(putJson("/api/topics/config", JSONObject().put("enabled", enabled)))

/** The main chat as a mixed list of messages, cards, markers, tag headers and groups; the page holds [limit] visible items. */
suspend fun HqClient.topicsView(threadId: String, limit: Int = TOPICS_PAGE, before: String? = null, after: String? = null, around: String? = null, raw: ((String) -> Unit)? = null): TopicsView =
    send(authed("/api/threads/${enc(threadId)}/messages?view=topics&${cursorQuery(limit, before, after, around)}").build()) { body ->
        raw?.invoke(body)
        TopicsWire.view(body)
    }

/** One topic's own messages across every stretch, folded and settled ones included, oldest first. [id] is a topic id or any tag it ever had. */
suspend fun HqClient.topicMessages(id: String, limit: Int = TOPICS_PAGE, before: String? = null, after: String? = null, around: String? = null): TopicsView =
    send(authed("/api/topics/${enc(id)}/messages?${cursorQuery(limit, before, after, around)}").build(), parse = TopicsWire::view)

/** What to open for a deep link to [messageId]: its card or its topic, else the message in the main chat. */
suspend fun HqClient.locateTopic(messageId: String): Placement =
    send(authed("/api/topics/locate?message_id=${enc(messageId)}").build(), parse = TopicsWire::placement)

suspend fun HqClient.topicDetail(id: String): TopicDetail? =
    send(authed("/api/topics/${enc(id)}").build(), parse = TopicsWire::detail)

/** Topics for a picker (merge, move, fold into), most recently active first. It is not a screen. */
suspend fun HqClient.listTopics(state: String = "all", query: String? = null, limit: Int = 50): List<Topic> =
    send(authed("/api/topics?state=${enc(state)}&limit=$limit" + (query?.takeIf { it.isNotBlank() }?.let { "&q=${enc(it)}" } ?: "")).build(), parse = TopicsWire::topics)

/** Every topic for the Topics screen, with the chats of those that have one when this HQ sends them on the list. */
suspend fun HqClient.topicSet(limit: Int): TopicSet =
    send(authed("/api/topics?state=all&limit=$limit").build(), parse = TopicsWire::topicSet)

/** The open topics that have a chat of their own: a second read, for an HQ whose list does not carry the chats ([TopicSet.withChats]). */
suspend fun HqClient.topicChats(limit: Int = 30): List<Topic> =
    send(authed("/api/topics?state=open&has_chat=1&limit=$limit").build(), parse = TopicsWire::topics)

/** The thread of a topic's chat, made on first use. */
suspend fun HqClient.openTopicChat(id: String): String =
    postJson("/api/topics/${enc(id)}/chat", JSONObject()).getString("thread_id")

/** What an edit from [fromMessageId] would delete that belongs to topics, so the app can warn before the owner sends. */
suspend fun HqClient.editImpact(threadId: String, fromMessageId: String): EditImpact =
    send(authed("/api/threads/${enc(threadId)}/edit-impact?from=${enc(fromMessageId)}").build(), parse = TopicsWire::editImpact)

private fun actionBody(opId: String?, build: JSONObject.() -> Unit = {}): JSONObject = JSONObject().apply(build).apply { opId?.let { put("client_op_id", it) } }

private suspend fun HqClient.act(path: String, body: JSONObject): TopicActionResult = TopicsWire.action(postJson(path, body))

/** Folds messages into a topic. Loose ones join [into]; ones already in another topic stay there and are folded with it. */
suspend fun HqClient.foldMessages(messageIds: List<String>, into: TopicTarget, opId: String? = null): TopicActionResult =
    act("/api/topics/fold", actionBody(opId) { put("message_ids", JSONArray(messageIds)); put("into", into.toJson()) })

suspend fun HqClient.renameTopic(id: String, name: String, opId: String? = null): TopicActionResult =
    act("/api/topics/${enc(id)}/rename", actionBody(opId) { put("name", name) })

suspend fun HqClient.mergeTopic(id: String, into: String, opId: String? = null): TopicActionResult =
    act("/api/topics/${enc(id)}/merge", actionBody(opId) { put("into", into) })

/** Moves messages out of a topic; [to] `Loose` takes them out of every topic. */
suspend fun HqClient.moveMessages(id: String, messageIds: List<String>, to: TopicTarget, opId: String? = null): TopicActionResult =
    act("/api/topics/${enc(id)}/move", actionBody(opId) { put("message_ids", JSONArray(messageIds)); put("to", to.toJson()) })

suspend fun HqClient.keepTopicOpen(id: String, keep: Boolean, opId: String? = null): TopicActionResult =
    act("/api/topics/${enc(id)}/keep-open", actionBody(opId) { put("kept_open", keep) })

/** Dissolves the topic. No message is deleted: they go back to loose in the main chat. */
suspend fun HqClient.removeTopic(id: String, opId: String? = null): TopicActionResult =
    act("/api/topics/${enc(id)}/remove", actionBody(opId))

/** A settled topic returns as a card at the latest place; its history does not move. */
suspend fun HqClient.bringTopicBack(id: String, opId: String? = null): TopicActionResult =
    act("/api/topics/${enc(id)}/bring-back", actionBody(opId))

/** Undoes a fold, rename, merge, move or removal by the id an action answered with. */
suspend fun HqClient.undoTopicEvent(eventId: Long): TopicActionResult =
    act("/api/topics/events/$eventId/undo", JSONObject())

const val TOPICS_PAGE = 40
