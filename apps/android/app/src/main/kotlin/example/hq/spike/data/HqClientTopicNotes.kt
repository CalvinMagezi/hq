package example.hq.spike.data

import java.net.URLEncoder
import org.json.JSONObject

// The calls of Vault V3: a topic's notes and folders, and the topics a folder is in. The wire is docs/TOPICS_CONTRACT.md section 10.

private fun enc(s: String): String = URLEncoder.encode(s, "UTF-8")

/** The pins, which of them HQ reads, and the cap (docs/PINNED_NOTES.md). */
suspend fun HqClient.pinnedReport(): PinnedReport = send(authed("/api/pinned").build(), parse = PinnedWire::report)

/** A topic's notes a page at a time, newest first. [id] is a topic id or any tag it ever had. */
suspend fun HqClient.topicNotes(id: String, limit: Int = TOPIC_NOTES_PAGE, offset: Int = 0): TopicNotes =
    send(authed("/api/topics/${enc(id)}/notes?limit=$limit&offset=$offset").build(), parse = TopicNotesWire::page)

/** The topics a folder is in, directly or through a parent folder. Null while Topics is off or on an HQ without them. */
suspend fun HqClient.folderTopics(path: String): List<TopicRef>? =
    send(authed("/api/note?path=${enc(path)}").build()) { TopicNotesWire.topicsOf(JSONObject(it)) }

private fun pathBody(path: String, opId: String?): JSONObject = JSONObject().put("path", path).apply { opId?.let { put("client_op_id", it) } }

/** The owner puts a note in a topic. Clears an earlier removal. */
suspend fun HqClient.addTopicNote(id: String, path: String, opId: String? = null): TopicActionResult = TopicsWire.action(postJson("/api/topics/${enc(id)}/notes/add", pathBody(path, opId)))

/** Takes a note out of a topic, and remembers that, however it was in. */
suspend fun HqClient.removeTopicNote(id: String, path: String, opId: String? = null): TopicActionResult = TopicsWire.action(postJson("/api/topics/${enc(id)}/notes/remove", pathBody(path, opId)))

/** Every note in the folder and below belongs to the topic. */
suspend fun HqClient.bindTopicFolder(id: String, path: String, opId: String? = null): TopicActionResult = TopicsWire.action(postJson("/api/topics/${enc(id)}/folders/bind", pathBody(path, opId)))

suspend fun HqClient.unbindTopicFolder(id: String, path: String, opId: String? = null): TopicActionResult = TopicsWire.action(postJson("/api/topics/${enc(id)}/folders/unbind", pathBody(path, opId)))

/** An empty topic, to give a folder a subject. */
suspend fun HqClient.createTopic(name: String, opId: String? = null): TopicActionResult =
    TopicsWire.action(postJson("/api/topics", JSONObject().put("name", name).apply { opId?.let { put("client_op_id", it) } }))

const val TOPIC_NOTES_PAGE = 50
