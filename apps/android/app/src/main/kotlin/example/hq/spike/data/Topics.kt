package example.hq.spike.data

import org.json.JSONArray
import org.json.JSONObject

/*
 * The wire of Topics, contract version 1 (docs/TOPICS_CONTRACT.md; the Rust shapes are hq_db::topics::wire and its tests pin each
 * JSON). A topic is a view over messages of the one main chat, never a chat: the word in the code and the API is `topic`, and
 * `thread` keeps meaning a chat. Everything here reads defensively: a field or an item kind this app does not know is skipped.
 */

/** The objects of an array, skipping any element that is not one: a malformed entry is dropped, never an error. */
internal fun JSONArray?.objectsLenient(): List<JSONObject> = if (this == null) emptyList() else (0 until length()).mapNotNull { optJSONObject(it) }

/** A topic named inside another object. [tag] has no `#`. */
data class TopicRef(val id: String, val tag: String, val name: String) {
    companion object {
        fun from(o: JSONObject?): TopicRef? {
            if (o == null) return null
            val id = o.optString("id", "").ifBlank { return null }
            return TopicRef(id, o.optString("tag", ""), o.optString("name", ""))
        }

        fun listFrom(a: JSONArray?): List<TopicRef> = a.objectsLenient().mapNotNull(::from)
    }
}

enum class TopicState { Open, Settled }

data class Topic(
    val ref: TopicRef,
    val state: TopicState,
    val keptOpen: Boolean,
    val initiativeId: String?,
    val createdAt: String,
    val lastActivityAt: String,
    val settledAt: String?,
    val messageCount: Int,
    /** The latest stretch is folded into a card. */
    val folded: Boolean,
    /** Something in it waits on the owner; such a card is never collapsed into a group. */
    val needsOwner: Boolean,
    /** A helper or task of this topic is running. */
    val running: Boolean,
    /** The topic's own chat (contract section 11); null until its first message there, and from an HQ without topic chats. */
    val chat: TopicChat? = null,
    /** One line of where it stands; null until HQ has written one, and from an HQ that does not send it. */
    val line: String? = null,
    /** What is still blocked or in review, from HQ's own task list. */
    val openWork: OpenWork? = null,
) {
    val id: String get() = ref.id
    val name: String get() = ref.name
    val tag: String get() = ref.tag

    companion object {
        /** A topic page object: the topic's own fields sit beside the ref's (`id`, `tag`, `name`). */
        fun from(o: JSONObject?): Topic? {
            val ref = TopicRef.from(o) ?: return null
            return Topic(
                ref = ref,
                state = if (o!!.optString("state") == "settled") TopicState.Settled else TopicState.Open,
                keptOpen = o.optBoolean("kept_open", false),
                initiativeId = o.optStringOrNull("initiative_id"),
                createdAt = o.optString("created_at", ""),
                lastActivityAt = o.optString("last_activity_at", ""),
                settledAt = o.optStringOrNull("settled_at"),
                messageCount = o.optInt("message_count", 0),
                folded = o.optBoolean("folded", false),
                needsOwner = o.optBoolean("needs_owner", false),
                running = o.optBoolean("running", false),
                chat = TopicChat.from(o.optJSONObject("chat")),
                line = o.optStringOrNull("line"),
                openWork = o.optJSONObject("open_work")?.let { OpenWork(it.optString("title"), it.optString("status"), it.optInt("count", 1)) },
            )
        }

        fun listFrom(a: JSONArray?): List<Topic> = a.objectsLenient().mapNotNull(::from)
    }
}

/** A topic's own chat: an ordinary thread whose replies run beside the main chat's. */
data class TopicChat(
    val threadId: String, val running: Boolean, val needsOwner: Boolean, val lastReplyAt: String?,
    /** HQ answered in it since the owner last had it on screen, on any device. False from an HQ that does not say. */
    val unread: Boolean = false,
) {
    companion object {
        fun from(o: JSONObject?): TopicChat? {
            val id = o?.optString("thread_id", "")?.ifBlank { null } ?: return null
            return TopicChat(id, o.optBoolean("running", false), o.optBoolean("needs_owner", false), o.optStringOrNull("last_reply_at"), o.optBoolean("unread", false))
        }
    }
}

/** Every topic. [withChats]: each one that has a chat of its own carries it, so the chats need no read of their own; false from an older HQ. */
data class TopicSet(val topics: List<Topic>, val withChats: Boolean)

/** `GET /api/topics/config`. A 404 means an old server: the app shows the flat chat and no topic UI. */
data class TopicsConfig(val contract: Int, val enabled: Boolean, val foldAfterMinutes: Int, val settleAfterDays: Int) {
    companion object {
        fun from(o: JSONObject) = TopicsConfig(o.optInt("contract", 0), o.optBoolean("enabled", false), o.optInt("fold_after_minutes", 60), o.optInt("settle_after_days", 7))
    }
}

/** One entry of the mixed list `view=topics` returns, oldest first. Render by [itemId]. */
sealed interface TopicItem {
    val itemId: String

    /** A message exactly as the flat chat sends it; [topic] is set when it belongs to one (for a `#tag` label). */
    data class Msg(override val itemId: String, val message: StoredMessage, val topic: TopicRef?) : TopicItem

    /** A folded topic's latest stretch: [count] messages are hidden behind it. [stretches] earlier stretches show as [Marker]s. */
    data class Card(
        override val itemId: String, val topic: TopicRef, val foldId: String, val count: Int, val firstMessageId: String, val lastMessageId: String,
        val stretches: Int, val line: String?, val needsOwner: Boolean, val running: Boolean, val foldedAt: String, val lastActivityAt: String,
        /** Time of the stretch's first message; empty from a server that does not send it yet. */
        val firstAt: String = "",
        /** Present only while the undo route would still accept it: show Undo only when it is set. */
        val undoEvent: Long? = null,
    ) : TopicItem

    /** An earlier folded stretch of a topic, one line at its own time. */
    data class Marker(
        override val itemId: String, val topic: TopicRef, val foldId: String, val count: Int, val firstMessageId: String, val lastMessageId: String, val at: String,
        /** Time of the stretch's first message ([at] stays the last one's); empty from an older server. */
        val firstAt: String = "",
    ) : TopicItem

    /** Above each stretch of a settled topic, so its messages read under their `#tag`. [messageCount] is the whole topic's; [settledAt] is null while it is open. */
    data class TagHeader(override val itemId: String, val topic: TopicRef, val at: String, val messageCount: Int = 0, val settledAt: String? = null) : TopicItem

    /** Neighbouring quiet cards collapsed into one "N topics" row; [topics] is at most three, newest first. */
    data class Group(override val itemId: String, val count: Int, val topics: List<TopicRef>, val foldIds: List<String>, val firstAt: String, val lastAt: String) : TopicItem
}

/** `GET /api/threads/{id}/messages?view=topics` and `GET /api/topics/{id}/messages`. [flat] means every item is a message. */
data class TopicsView(val flat: Boolean, val rev: Long, val items: List<TopicItem>, val older: String?, val newer: String?) {
    val messages: List<StoredMessage> get() = items.filterIsInstance<TopicItem.Msg>().map { it.message }
}

/**
 * What to open for a deep link to one message. [topic] is null when the message is loose; [foldId] when nothing hides it.
 * [itemId] is the item of the mixed list that stands for the message: `card:<fold>`, `marker:<fold>` or `m:<message id>`.
 */
data class Placement(val topic: TopicRef?, val foldId: String?, val settled: Boolean, val threadId: String? = null, val itemId: String? = null)

data class LinkedTask(val id: String, val displayId: String, val title: String, val status: String, val needsOwner: Boolean = false, val waitingOn: String? = null)

/** The one task to name for a topic and how many are left in all. */
data class OpenWork(val title: String, val status: String, val count: Int)
data class LinkedSession(val id: String, val name: String, val state: String)
data class RelatedTopic(val topic: TopicRef, val kind: String, val score: Double)

/** `GET /api/topics/{id}`: a topic's page. [summary] and [related] are empty until the server builds them (R4, R5). */
data class TopicDetail(
    val topic: Topic, val stretches: Int, val tasks: List<LinkedTask>, val sessions: List<LinkedSession>, val pullRequests: List<String>,
    val related: List<RelatedTopic>, val summary: String?,
    /** The first notes of the topic and the folders bound to it (Vault V3); null and empty from a server that does not send them. */
    val notes: TopicNotes? = null, val folders: List<String> = emptyList(),
    /** The last things said about it elsewhere, oldest first, while its own chat is empty. */
    val recent: List<TopicSaidLine> = emptyList(),
    /** Ready messages for its chat; null when HQ offers none. */
    val starters: TopicStarters? = null,
)

/** One earlier message of a topic, cut short. */
data class TopicSaidLine(val messageId: String, val byOwner: Boolean, val text: String, val createdAt: String)

/** What the owner may want to say next in a topic's chat. They stand only while [after] is still its newest message (null: it is empty). */
data class TopicStarters(val items: List<String>, val after: String?)

/** The answer to every topic action. [undoEvent] is what the undo route takes; [topics] are the topics the action changed. */
data class TopicActionResult(val rev: Long, val undoEvent: Long?, val topics: List<Topic>, val foldId: String?)

/** What an edit from main would drop: messages that belong to topics (`GET /api/threads/{id}/edit-impact`). */
data class EditImpact(val messages: Int, val topics: List<TopicRef>)

/** `topics:sync`: topics of [threadId] changed; a client holding a smaller [rev] refetches what it shows. */
data class TopicsSyncFrame(val threadId: String?, val rev: Long, val topicIds: List<String>)

/** Where a folded or moved message goes. */
sealed interface TopicTarget {
    data class Existing(val id: String) : TopicTarget
    data class Named(val name: String) : TopicTarget
    data object Loose : TopicTarget

    fun toJson(): Any = when (this) {
        is Existing -> JSONObject().put("topic", JSONObject().put("id", id))
        is Named -> JSONObject().put("new", JSONObject().put("name", name))
        Loose -> "loose"
    }
}

/** HQ's offer to fold messages into a topic (`meta.fold_offer`): a name and the messages. Anything else is not an offer. */
data class FoldOffer(val name: String, val messageIds: List<String>) {
    companion object {
        fun from(o: JSONObject?): FoldOffer? {
            if (o == null) return null
            val name = o.optString("name", "").trim()
            val ids = o.optJSONArray("message_ids").strings().filter { it.isNotBlank() }
            return if (name.isNotEmpty() && name.length <= MAX_NAME && ids.isNotEmpty()) FoldOffer(name, ids) else null
        }

        private const val MAX_NAME = 80
    }
}

/** The codes an action's `{"error": "<code>"}` answer carries, so the app can say what went wrong in words. */
enum class TopicError(val code: String) {
    UnknownTopic("unknown_topic"), UnknownMessage("unknown_message"), TopicsOff("topics_off"), Changed("changed"), AlreadyUndone("already_undone"),
    BadName("bad_name"), BadMessages("bad_messages"), SameTopic("same_topic"), OwnerOnly("owner_only"), BadPath("bad_path"), UnknownNote("unknown_note");

    companion object {
        fun of(code: String?): TopicError? = entries.firstOrNull { it.code == code }
        fun of(e: HqUnavailable): TopicError? = of(e.serverMessage)
    }
}

/** Reads the JSON of the topics routes. Pure, so every shape is tested without a phone. */
object TopicsWire {
    fun config(body: String): TopicsConfig = TopicsConfig.from(JSONObject(body))

    fun item(o: JSONObject): TopicItem? = try {
        val id = o.optString("item_id", "").ifBlank { null }
        when (o.optString("kind")) {
            "message" -> id?.let { i -> o.optJSONObject("message")?.let { TopicItem.Msg(i, StoredMessage.from(it), TopicRef.from(o.optJSONObject("topic"))) } }
            "card" -> id?.let { i -> TopicRef.from(o.optJSONObject("topic"))?.let { t ->
                TopicItem.Card(
                    i, t, o.optString("fold_id", ""), o.optInt("count", 0), o.optString("first_message_id", ""), o.optString("last_message_id", ""),
                    o.optInt("stretches", 0), o.optStringOrNull("line")?.takeIf { it.isNotBlank() }, o.optBoolean("needs_owner", false), o.optBoolean("running", false),
                    o.optString("folded_at", ""), o.optString("last_activity_at", ""),
                    o.optString("first_at", ""), if (o.has("undo_event") && !o.isNull("undo_event")) o.optLong("undo_event") else null,
                )
            } }
            "marker" -> id?.let { i -> TopicRef.from(o.optJSONObject("topic"))?.let { t ->
                TopicItem.Marker(i, t, o.optString("fold_id", ""), o.optInt("count", 0), o.optString("first_message_id", ""), o.optString("last_message_id", ""), o.optString("at", ""), o.optString("first_at", ""))
            } }
            "tag_header" -> id?.let { i -> TopicRef.from(o.optJSONObject("topic"))?.let { TopicItem.TagHeader(i, it, o.optString("at", ""), o.optInt("message_count", 0), o.optStringOrNull("settled_at")) } }
            "group" -> id?.let { i ->
                TopicItem.Group(i, o.optInt("count", 0), TopicRef.listFrom(o.optJSONArray("topics")), o.optJSONArray("fold_ids").strings(), o.optString("first_at", ""), o.optString("last_at", ""))
            }
            // A kind this app does not know is skipped, never an error (contract rule 1).
            else -> null
        }
    } catch (e: org.json.JSONException) {
        null
    }

    fun view(body: String): TopicsView {
        val o = JSONObject(body)
        return TopicsView(
            flat = o.optString("view") != "topics",
            rev = o.optLong("rev", 0),
            items = o.optJSONArray("items").objectsLenient().mapNotNull(::item),
            older = o.optStringOrNull("older"),
            newer = o.optStringOrNull("newer"),
        )
    }

    fun placement(body: String): Placement {
        val o = JSONObject(body)
        return Placement(TopicRef.from(o.optJSONObject("topic")), o.optStringOrNull("fold_id"), o.optBoolean("settled", false), o.optStringOrNull("thread_id"), o.optStringOrNull("item_id"))
    }

    fun detail(body: String): TopicDetail? {
        val o = JSONObject(body)
        // A topic's page carries its chat beside the topic, a list carries it inside each row.
        val topic = Topic.from(o.optJSONObject("topic"))?.let { it.copy(chat = TopicChat.from(o.optJSONObject("chat"))) } ?: return null
        return TopicDetail(
            topic, o.optInt("stretches", 0),
            o.optJSONArray("tasks").objectsLenient().map { LinkedTask(it.optString("id"), it.optString("display_id"), it.optString("title"), it.optString("status"), it.optBoolean("needs_owner", false), it.optStringOrNull("waiting_on")) },
            o.optJSONArray("sessions").objectsLenient().map { LinkedSession(it.optString("id"), it.optString("name"), it.optString("state")) },
            o.optJSONArray("pull_requests").strings(),
            o.optJSONArray("related").objectsLenient().mapNotNull { r -> TopicRef.from(r.optJSONObject("topic"))?.let { RelatedTopic(it, r.optString("kind"), r.optDouble("score", 0.0)) } },
            o.optStringOrNull("summary")?.takeIf { it.isNotBlank() },
            TopicNotesWire.notes(o.optJSONObject("notes")),
            o.optJSONArray("folders").strings(),
            o.optJSONArray("recent").objectsLenient().mapNotNull { r ->
                val id = r.optString("message_id", "").ifBlank { return@mapNotNull null }
                val text = r.optString("text", "").ifBlank { return@mapNotNull null }
                TopicSaidLine(id, r.optString("role") == "user", text, r.optString("created_at", ""))
            },
            o.optJSONObject("starters")?.let { s -> TopicStarters(s.optJSONArray("items").strings().filter { it.isNotBlank() }, s.optStringOrNull("after")) },
        )
    }

    fun topics(body: String): List<Topic> = Topic.listFrom(JSONObject(body).optJSONArray("topics"))

    fun topicSet(body: String): TopicSet = JSONObject(body).let { TopicSet(Topic.listFrom(it.optJSONArray("topics")), it.optBoolean("chats", false)) }

    fun action(o: JSONObject) = TopicActionResult(
        rev = o.optLong("rev", 0),
        undoEvent = if (o.has("undo_event") && !o.isNull("undo_event")) o.optLong("undo_event") else null,
        topics = Topic.listFrom(o.optJSONArray("topics")),
        foldId = o.optStringOrNull("fold_id"),
    )

    fun editImpact(body: String): EditImpact {
        val o = JSONObject(body)
        return EditImpact(o.optInt("messages", 0), TopicRef.listFrom(o.optJSONArray("topics")))
    }

    fun sync(thread: String?, o: JSONObject) = TopicsSyncFrame(thread, o.optLong("rev", 0), o.optJSONArray("topic_ids").strings())
}
