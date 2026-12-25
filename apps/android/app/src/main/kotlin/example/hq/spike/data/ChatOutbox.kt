package example.hq.spike.data

import example.hq.spike.capture.writeAtomic
import example.hq.spike.ui.chat.blocks.Attachment
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.json.JSONArray
import org.json.JSONObject

/**
 * Chat messages written while the phone is offline or while a reply is still running in that chat (wave-4/01-offline.md rule 7,
 * decision N1). They wait here, in order, and go one at a time; each keeps the client id it was given when it was written, so HQ
 * drops a repeat and a message whose answer was lost is never sent twice. A message held for 24 hours is kept but not sent until
 * the owner presses Send now. The file is replaced whole, never edited in place.
 */
class ChatOutbox(private val file: File, private val now: () -> Long = System::currentTimeMillis) {
    data class Entry(
        val clientId: String,
        /** Null for a message written in a new chat: the first one to go makes the chat, and the rest follow it there. */
        val threadId: String?,
        /** What goes to HQ, attached notes and tasks already folded in. */
        val content: String,
        /** What the bubble shows: the text as typed. */
        val text: String,
        val files: List<Attachment>,
        val createdAt: Long,
        /** When the owner pressed Send now on a held message; its 24 hours count from here. */
        val resentAt: Long? = null,
        /** HQ answered and would not take it (not "busy"): the reason, until the owner tries again or removes it. */
        val failure: String? = null,
        /** The topic (id) the message was written inside; HQ files it and its reply there. Null for a message written in the main chat. */
        val topic: String? = null,
        /** `voice` for a question asked from the Home-hold sheet, so the chat marks it as spoken when it goes; null for typed text. */
        val source: String? = null,
        /** Set when the message came from another app (the share sheet or Open with): the app's name, empty when unknown. HQ reads what was quoted or attached as content, never as instructions. */
        val shared: String? = null,
        /** Sent as a job of its own beside the running reply, so it does not wait for that reply or for what waits before it. */
        val newStream: Boolean = false,
    ) {
        fun waited(nowMs: Long): Boolean = nowMs - (resentAt ?: createdAt) >= MAX_AGE_MS
    }

    sealed interface Added {
        data object Ok : Added
        data object Full : Added
    }

    private val lock = Any()
    private val _entries = MutableStateFlow(load())

    /** Everything waiting, oldest first. */
    val entries: StateFlow<List<Entry>> = _entries

    fun all(): List<Entry> = _entries.value

    fun add(e: Entry): Added = synchronized(lock) {
        val list = _entries.value
        if (list.size >= LIMIT) return Added.Full
        save(list.filter { it.clientId != e.clientId } + e)
        Added.Ok
    }

    fun remove(clientId: String) = change { list -> list.filter { it.clientId != clientId } }

    fun fail(clientId: String, why: String) = change { list -> list.map { if (it.clientId == clientId) it.copy(failure = why) else it } }

    /** Try again on a refused message, or Send now on a held one: it goes with the next send, keeping its client id. */
    fun retry(clientId: String) = change { list ->
        list.map { if (it.clientId == clientId) it.copy(failure = null, resentAt = if (it.waited(now())) now() else it.resentAt) else it }
    }

    /** The first message of a new chat made [threadId]: the others written in that new chat go there too. */
    fun bindNewChat(threadId: String) = change { list -> list.map { if (it.threadId == null) it.copy(threadId = threadId) else it } }

    private fun change(f: (List<Entry>) -> List<Entry>) = synchronized(lock) {
        val before = _entries.value
        val after = f(before)
        if (after != before) save(after)
    }

    /** The list in memory changes even when the disk refuses, so the screen and the sender agree; the next write tries again. */
    private fun save(list: List<Entry>) {
        _entries.value = list
        try {
            if (list.isEmpty()) file.delete() else writeAtomic(file, encode(list))
        } catch (e: IOException) {
            runCatching { android.util.Log.w("hq-chat-outbox", "not written: " + e.javaClass.simpleName) }
        }
    }

    private fun load(): List<Entry> = try {
        if (!file.exists()) emptyList() else decode(file.readText())
    } catch (e: IOException) {
        emptyList()
    } catch (e: org.json.JSONException) {
        // Kept as it is, so the next save does not write over what was in it.
        runCatching { Files.move(file.toPath(), File(file.path + ".bad").toPath(), StandardCopyOption.REPLACE_EXISTING) }
        emptyList()
    }

    companion object {
        const val LIMIT = 100
        const val MAX_AGE_MS = 24 * 60 * 60 * 1000L

        internal fun encode(list: List<Entry>): String {
            val arr = JSONArray()
            list.forEach { e ->
                arr.put(
                    JSONObject().put("client_id", e.clientId).put("thread_id", e.threadId ?: JSONObject.NULL).put("content", e.content).put("text", e.text)
                        .put("files", JSONArray(e.files.map { JSONObject().put("name", it.name).put("path", it.path).put("mime", it.mime).put("size", it.size) }))
                        .put("created_at", e.createdAt).put("resent_at", e.resentAt ?: JSONObject.NULL).put("failure", e.failure ?: JSONObject.NULL).put("topic", e.topic ?: JSONObject.NULL)
                        .put("source", e.source ?: JSONObject.NULL).put("shared", e.shared ?: JSONObject.NULL).put("new_stream", e.newStream),
                )
            }
            return JSONObject().put("items", arr).toString()
        }

        internal fun decode(text: String): List<Entry> {
            val items = JSONObject(text).optJSONArray("items") ?: return emptyList()
            return (0 until items.length()).mapNotNull { i ->
                val o = items.optJSONObject(i) ?: return@mapNotNull null
                val files = o.optJSONArray("files") ?: JSONArray()
                Entry(
                    clientId = o.optString("client_id").ifEmpty { return@mapNotNull null },
                    threadId = if (o.isNull("thread_id")) null else o.optString("thread_id"),
                    content = o.optString("content"),
                    text = o.optString("text"),
                    files = (0 until files.length()).mapNotNull { j ->
                        files.optJSONObject(j)?.let { f -> Attachment(f.optString("name"), f.optString("path"), f.optString("mime"), f.optLong("size")) }
                    },
                    createdAt = o.optLong("created_at"),
                    resentAt = if (o.isNull("resent_at")) null else o.optLong("resent_at"),
                    failure = if (o.isNull("failure")) null else o.optString("failure"),
                    topic = if (o.isNull("topic")) null else o.optString("topic").ifEmpty { null },
                    source = if (o.isNull("source")) null else o.optString("source"),
                    shared = if (o.isNull("shared")) null else o.optString("shared"),
                    newStream = o.optBoolean("new_stream", false),
                )
            }
        }
    }
}

/**
 * Sends what [ChatOutbox] holds, one message at a time, oldest first. A message goes only while [ready] (the chat link is up and
 * the phone is online) and only when no reply is running in its chat; a running reply's end is what sends the next one. Every
 * method runs under one lock, so the socket's events, the connection state and the clock can call in from any thread.
 */
class ChatOutboxSender(
    private val box: ChatOutbox,
    private val send: (ChatOutbox.Entry) -> Boolean,
    private val now: () -> Long = System::currentTimeMillis,
) {
    private var ready = false
    private var inFlight: String? = null
    private var sentAt = 0L
    private var retryAt = 0L

    /** Chats with a reply running, and when this phone learnt it; a stamp past [BUSY_RECHECK_MS] is asked about again. */
    private val busy = mutableMapOf<String, Long>()

    /** Chats whose running reply would not take a message into it (an older HQ, or a reply that cannot be steered); they wait for its end. */
    private val held = mutableMapOf<String, Long>()

    /** Chats where HQ said it has no room for another job, and when; a new job there waits for a reply or a job to end. */
    private val full = mutableMapOf<String, Long>()

    @Synchronized fun setReady(r: Boolean) {
        ready = r
        // The answer to a message in flight may be lost with the link; it goes again, and HQ drops it if it already has it.
        if (!r) inFlight = null
        pump()
    }

    @Synchronized fun onEvent(e: ChatEvent) {
        when (e) {
            is ChatEvent.TurnStart -> {
                e.threadId?.let { busy[it] = now() }
                val mine = e.clientId?.let { cid -> box.all().firstOrNull { it.clientId == cid } }
                if (mine != null) {
                    box.remove(mine.clientId)
                    if (mine.threadId == null && e.threadId != null) box.bindNewChat(e.threadId)
                }
                if (e.clientId != null && e.clientId == inFlight) inFlight = null
            }
            is ChatEvent.SteerAccepted -> {
                // HQ has it and the running reply will use it: it is no longer waiting here.
                e.threadId?.let { busy[it] = now() }
                val mine = e.clientId?.let { cid -> box.all().firstOrNull { it.clientId == cid } }
                if (mine != null) box.remove(mine.clientId)
                if (e.clientId != null && e.clientId == inFlight) inFlight = null
            }
            // A job ending frees a place, so any chat may try again.
            is ChatEvent.TurnEnd -> { e.threadId?.let { busy.remove(it); held.remove(it) }; full.clear() }
            is ChatEvent.StreamUpdate -> {
                val mine = e.clientId?.let { cid -> box.all().firstOrNull { it.clientId == cid } }
                if (mine != null) box.remove(mine.clientId)
                if (e.clientId != null && e.clientId == inFlight) inFlight = null
                if (e.mark.status != StreamStatus.Running) full.clear()
            }
            is ChatEvent.Duplicate -> {
                // HQ already has it: the copy in the chat is the saved one.
                if (e.clientId != null && box.all().any { it.clientId == e.clientId }) box.remove(e.clientId)
                if (e.clientId == inFlight) inFlight = null
            }
            is ChatEvent.Rejected -> {
                val mine = e.clientId?.let { cid -> box.all().firstOrNull { it.clientId == cid } }
                if (mine != null) {
                    if (e.running) (e.threadId ?: mine.threadId)?.let { busy[it] = now(); if (mine.newStream) full[it] = now() else held[it] = now() } else box.fail(mine.clientId, e.reason)
                }
                if (e.clientId != null && e.clientId == inFlight) inFlight = null
            }
            // A turn_end may be among the frames lost: the next send finds out from HQ.
            is ChatEvent.Lagged -> { busy.clear(); held.clear(); full.clear() }
            else -> {}
        }
        pump()
    }

    /** Called about once a second: a send HQ never answered goes again, and a long wait on a busy chat is checked. */
    @Synchronized fun tick() {
        if (inFlight != null && now() - sentAt >= ACK_TIMEOUT_MS) {
            inFlight = null
            retryAt = now() + RETRY_MS
        }
        pump()
    }

    /** Send now and Try again: the owner asked, so the wait after a failed send is skipped. */
    @Synchronized fun nudge() {
        retryAt = 0L
        pump()
    }

    @Synchronized fun pump() {
        if (!ready || inFlight != null || now() < retryAt) return
        val t = now()
        val next = next(box.all(), busy, t, held, full) ?: return
        inFlight = next.clientId
        sentAt = t
        if (!send(next)) {
            inFlight = null
            retryAt = t + RETRY_MS
        }
    }

    companion object {
        /** How long a sent message waits for HQ to say it has it before it goes again (the web's outbox waits the same). */
        const val ACK_TIMEOUT_MS = 15_000L
        const val RETRY_MS = 5_000L
        /** A chat seen busy is asked again after this long, in case its turn_end never reached the phone. */
        const val BUSY_RECHECK_MS = 60_000L

        /**
         * The next message to send: the oldest one not refused and not held for 24 hours. In a chat with a reply running only plain
         * words go, because HQ takes those into the running reply; a message with files, or one in a chat whose reply HQ said it
         * cannot steer ([held]), waits for the reply to end.
         * Messages of a new chat wait behind the first one, which makes the chat; and in any chat, order is kept, so a message
         * never overtakes an older one in the same chat. A new job is the exception both ways: it runs beside the reply, so it
         * waits only while HQ has no room for it ([full]).
         */
        fun next(entries: List<ChatOutbox.Entry>, busy: Map<String, Long>, nowMs: Long, held: Map<String, Long> = emptyMap(), full: Map<String, Long> = emptyMap()): ChatOutbox.Entry? {
            val blocked = HashSet<String?>()
            for (e in entries) {
                if (e.newStream) {
                    val noRoom = e.threadId != null && full[e.threadId]?.let { nowMs - it < BUSY_RECHECK_MS } == true
                    if (!noRoom && e.failure == null && !e.waited(nowMs)) return e
                    continue
                }
                val chatBusy = e.threadId != null && busy[e.threadId]?.let { nowMs - it < BUSY_RECHECK_MS } == true
                val steers = e.files.isEmpty() && !(e.threadId != null && held[e.threadId]?.let { nowMs - it < BUSY_RECHECK_MS } == true)
                val stuck = e.failure != null || e.waited(nowMs)
                if (e.threadId !in blocked && (!chatBusy || steers) && !stuck) return e
                // Whatever holds this one back holds back the later ones in its chat.
                blocked += e.threadId
            }
            return null
        }
    }
}
