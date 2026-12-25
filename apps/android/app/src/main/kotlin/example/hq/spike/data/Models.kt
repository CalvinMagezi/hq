package example.hq.spike.data

import org.json.JSONArray
import org.json.JSONObject

/** One chat thread as `GET /api/threads` returns it. */
data class ChatThread(
    val id: String,
    val title: String,
    val updatedAt: String,
    val preview: String?,
    val unread: Int,
    /** Marked Private by the owner: kept out of search on this phone while the app is locked or has no PIN. */
    val isPrivate: Boolean = false,
) {
    companion object {
        fun from(o: JSONObject) = ChatThread(
            id = o.getString("thread_id"),
            title = o.optString("title", ""),
            updatedAt = o.optString("updated_at", ""),
            preview = o.optStringOrNull("last_message_preview"),
            unread = o.optInt("unread_count", 0),
            isPrivate = o.optBoolean("private", false),
        )
    }
}

/** A tool call a reply made, from the saved `meta.tool_steps` or from live `tool_start` and `tool_end` frames. */
data class ToolStep(val id: String, val name: String, val args: String?, val result: String?, val durationMs: Long?, val words: StepWords? = null)

/** HQ's plain line for a step: a catalogue key (without `step_`) and the names that go in it. */
data class StepWords(val key: String, val params: Map<String, String> = emptyMap())

/** Something HQ offers to do under a reply (`meta.offer`), chosen on the device; the model never sees it. Yes sends [reply], or puts it in the composer when [send] is false. [laterUsed]: it already came back from Later once, so Later is not shown again. */
data class Offer(val kind: String, val line: String, val reply: String, val send: Boolean, val laterUsed: Boolean = false) {
    companion object {
        fun from(o: JSONObject?): Offer? {
            if (o == null) return null
            val kind = o.optString("kind", "")
            val line = o.optString("line", "")
            val reply = o.optString("reply", "")
            if (kind.isBlank() || line.isBlank() || reply.isBlank()) return null
            return Offer(kind, line, reply, o.optBoolean("send", false), o.optBoolean("later_used", false))
        }
    }
}

/** A file a reply made, as the server saved it: [path] is vault-relative and was checked there. */
data class ReplyFile(val name: String, val path: String, val mime: String, val size: Long, val note: String? = null, val fidelity: String? = null) {
    companion object {
        /** The entries that name a plain vault-relative path; anything else is dropped. */
        fun listFrom(a: JSONArray?): List<ReplyFile> {
            if (a == null) return emptyList()
            return (0 until a.length()).mapNotNull { i ->
                val o = a.optJSONObject(i) ?: return@mapNotNull null
                val path = o.optString("path", "")
                val name = o.optString("name", "").ifBlank { path.substringAfterLast('/') }
                if (path.isBlank() || path.startsWith("/") || path.contains("..") || name.isBlank()) null
                else ReplyFile(name, path, o.optString("mime", ""), o.optLong("size", 0), o.optString("note", "").ifBlank { null }?.takeIf { !it.startsWith("/") && !it.contains("..") }, o.optString("fidelity", "").ifBlank { null })
            }
        }
    }
}

/** A saved message. `meta` is present on replies that did more than talk. */
data class StoredMessage(
    val id: String,
    val threadId: String,
    val role: String,
    val content: String,
    val createdAt: String,
    val tools: List<ToolStep>,
    val stopped: Boolean,
    /** HQ's own mark that the question was spoken (`meta.source`), and the id the sender gave it. */
    val source: String? = null,
    val clientId: String? = null,
    val offer: Offer? = null,
    /** The answers this card offers as buttons (`meta.quick_replies`), chosen on HQ; a tap sends that text as the reply to this card. */
    val quickReplies: List<String> = emptyList(),
    /** What those buttons are (`meta.quick_kind`). */
    val quickKind: QuickKind = QuickKind.Ask,
    /** The settings cards this reply shows (`meta.settings_cards`), by id; the card's rows and values are read from HQ when it is drawn. */
    val settingsCards: List<String> = emptyList(),
    /** Files this reply made, which the server checked against the vault (`meta.files`). */
    val files: List<ReplyFile> = emptyList(),
    /** The owner's marks, set by the server from the app and never by the model: the message this one answers, when it was starred, and off the record. */
    val replyTo: String? = null,
    val starredAt: String? = null,
    val offRecord: Boolean = false,
    /** The piece of work that wrote this message, the owner-facing notice mark and a driver's session, for the work rows. */
    val workMeta: WorkMeta = WorkMeta(),
    /** Outside-text source that tainted this reply (`meta.taint`), when non-null. */
    val taint: String? = null,
    /** Second opinions an advisor gave on this reply (`meta.advice`). */
    val advice: List<Advice> = emptyList(),
    /** The job this message started, or the one this answer came from (`meta.stream`). */
    val stream: StreamMark? = null,
) {
    val spoken: Boolean get() = role == "user" && source == SPOKEN

    companion object {
        const val SPOKEN = "voice"

        fun from(o: JSONObject): StoredMessage {
            val meta = o.optJSONObject("meta")
            return StoredMessage(
                id = o.getString("message_id"),
                threadId = o.optString("thread_id", ""),
                role = o.getString("role"),
                content = o.optString("content", ""),
                createdAt = o.optString("created_at", ""),
                tools = meta?.optJSONArray("tool_steps").toToolSteps(),
                stopped = meta?.optBoolean("stopped", false) ?: false,
                source = meta?.optString("source", "")?.ifBlank { null },
                clientId = meta?.optString("client_id", "")?.ifBlank { null },
                offer = Offer.from(meta?.optJSONObject("offer")),
                quickReplies = quickRepliesFrom(meta?.optJSONArray("quick_replies")),
                quickKind = QuickKind.from(meta?.optStringOrNull("quick_kind")),
                settingsCards = example.hq.spike.ui.chat.SettingsCards.idsFrom(meta?.optJSONArray("settings_cards")),
                files = ReplyFile.listFrom(meta?.optJSONArray("files")),
                replyTo = o.optStringOrNull("reply_to"),
                starredAt = o.optStringOrNull("starred_at"),
                offRecord = o.optBoolean("off_record", false),
                workMeta = WorkMeta.from(meta),
                taint = meta?.optStringOrNull("taint"),
                advice = Advice.listFrom(meta?.optJSONArray("advice")),
                stream = StreamMark.from(meta?.optJSONObject("stream")),
            )
        }
    }
}

/** What a reply's buttons are, in HQ's word for it. A card from before the word existed is a question. */
enum class QuickKind {
    /** A question: one answer closes it. */
    Ask,
    /** Things to work on, ticked off one by one. */
    Steps,
    /** What to say next: gone once the chat moves on. */
    Next;

    companion object {
        fun from(word: String?): QuickKind = when (word) {
            "steps" -> Steps
            "next" -> Next
            else -> Ask
        }
    }
}

/** The short, non-empty strings of `meta.quick_replies`, at most three; anything else is dropped, so a bad row shows no buttons. */
fun quickRepliesFrom(a: JSONArray?): List<String> {
    if (a == null) return emptyList()
    return (0 until a.length()).mapNotNull { i -> (a.opt(i) as? String)?.trim()?.takeIf { it.isNotEmpty() && it.length <= 80 } }.take(3)
}

/** A note's text as saved, front matter included. [truncated] when hq cut a very long note. */
data class NoteBody(
    val path: String, val content: String, val truncated: Boolean, val hash: String? = null,
    val writtenBy: String = WRITTEN_BY_YOU, val review: String? = null, val why: String? = null, val tags: List<String> = emptyList(),
    /** The topics this note is in (Vault V3); null while Topics is off or on an HQ without them, which is not the same as in none. */
    val topics: List<TopicRef>? = null,
    /** The chat message whose turn wrote this version, when HQ recorded one; the line that says why opens the chat there. */
    val turn: String? = null,
)

/** [mainThreadId]: the one chat every app, Telegram and Discord append to; null from an HQ older than that change. */
data class ThreadList(val threads: List<ChatThread>, val running: Set<String>, val mainThreadId: String? = null)

private fun JSONArray?.toToolSteps(): List<ToolStep> {
    if (this == null) return emptyList()
    return (0 until length()).map { i ->
        val s = getJSONObject(i)
        ToolStep(
            id = s.optString("id", ""),
            name = s.optString("name", ""),
            args = s.optStringOrNull("args"),
            result = s.optStringOrNull("result"),
            durationMs = if (s.has("duration_ms") && !s.isNull("duration_ms")) s.getLong("duration_ms") else null,
            words = s.optJSONObject("step").toStepWords(),
        )
    }
}

internal fun JSONObject?.toStepWords(): StepWords? {
    val key = this?.optString("key")?.takeIf { it.isNotBlank() } ?: return null
    val params = optJSONObject("params")
    return StepWords(key, params?.keys()?.asSequence()?.associateWith { params.optString(it) }.orEmpty())
}

internal fun JSONObject.optStringOrNull(key: String): String? = if (has(key) && !isNull(key)) getString(key) else null

/** Who wrote a note's current version, as HQ marks it. */
const val WRITTEN_BY_YOU = "you"
const val WRITTEN_BY_HQ = "hq"

/** Where a restored note went (`restored_to`). */
const val RESTORED_ORIGINAL = "original"
const val RESTORED_FOLDER = "folder"
const val RESTORED_VAULT = "vault"

/** The query string of a note search: the words, how many, and the three narrowings HQ knows. */
internal fun noteSearchQuery(query: String, limit: Int, folder: String?, writtenByHq: Boolean, tag: String?): String {
    fun enc(v: String) = java.net.URLEncoder.encode(v, "UTF-8")
    return buildString {
        append("q=").append(enc(query)).append("&limit=").append(limit)
        folder?.let { append("&folder=").append(enc(it)) }
        if (writtenByHq) append("&written_by=hq")
        tag?.takeIf { it.isNotBlank() }?.let { append("&tag=").append(enc(it.trimStart('#'))) }
    }
}

/** Reads what HQ says about a note without trusting its shape: an absent, null or odd field falls back to today's behaviour. */
internal object NoteWire {
    private val WRITERS = setOf(WRITTEN_BY_YOU, WRITTEN_BY_HQ, "import")
    private val RESTORED = setOf(RESTORED_ORIGINAL, RESTORED_FOLDER, RESTORED_VAULT)

    /** A string field that may be missing, null or blank; those read as absent. */
    fun text(o: JSONObject, key: String): String? = if (!o.has(key) || o.isNull(key)) null else (o.opt(key) as? String)?.takeIf { it.isNotBlank() }

    fun writtenBy(o: JSONObject): String = text(o, "written_by")?.takeIf { it in WRITERS } ?: WRITTEN_BY_YOU

    /** Only `new` and `changed` mean anything; any other word is no mark. */
    fun review(o: JSONObject): String? = text(o, "review")?.takeIf { it == "new" || it == "changed" }

    /** The tags that are strings; a null or a number among them is dropped. */
    fun tags(o: JSONObject): List<String> {
        val a = o.optJSONArray("tags") ?: return emptyList()
        return (0 until a.length()).mapNotNull { (a.opt(it) as? String)?.trim()?.takeIf(String::isNotEmpty) }
    }

    fun restoredTo(o: JSONObject): String = text(o, "restored_to")?.takeIf { it in RESTORED } ?: RESTORED_ORIGINAL

    fun item(o: JSONObject): HqClient.NoteItem = HqClient.NoteItem(
        o.getString("path"), o.optString("title", ""), o.optString("preview", ""), o.optString("mtime", ""), o.optBoolean("pinned", false),
        writtenBy(o), review(o), text(o, "why"), tags(o), o.optBoolean("hqReads", false),
    )

    fun body(o: JSONObject, path: String): NoteBody = NoteBody(
        o.optString("path", path), o.optString("content", ""), o.optBoolean("truncated", false), o.optString("hash", "").ifBlank { null },
        writtenBy(o), review(o), text(o, "why"), tags(o), TopicNotesWire.topicsOf(o), text(o, "turn"),
    )
}
