package example.hq.spike.data

import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import okhttp3.Response
import example.hq.spike.update.AppVisibility
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import example.hq.spike.ui.chat.blocks.Attachment
import org.json.JSONArray
import org.json.JSONObject

/** The owner's marks on a message they send: the message it answers, and off the record. The server stores them; the model never sets them. */
data class SendMarks(
    val replyTo: String? = null,
    val offRecord: Boolean = false,
    /** The topic (id or tag) the message was sent from inside; HQ files it and its reply there. Old servers ignore it. */
    val topic: String? = null,
    /** The owner saw that an edit from main drops messages that belong to topics, and sent it anyway. */
    val confirmDrop: Boolean = false,
    /** Do this as a job of its own beside the running reply. HQ ignores it when nothing is running. */
    val newStream: Boolean = false,
)

/** When the phone tells HQ which chat is in front of the owner, and when it has nothing to say. [last] is what HQ was told last. */
object PresenceRules {
    /** A change goes out at once, and a phone that keeps looking repeats it, because HQ believes a device for 45 seconds. */
    fun shouldSend(chat: String?, last: String?, sentAt: Long, now: Long): Boolean =
        chat != last || (chat != null && now - sentAt >= ChatConnection.HEARTBEAT_MS)

    /**
     * How long nothing needs doing unless the owner moves: until the next repeat while a chat is in front, a short wait when a frame
     * could not be sent, and null (until the owner moves) when no chat is and HQ knows it.
     */
    fun restMs(chat: String?, last: String?, sentAt: Long, now: Long): Long? = when {
        chat != last -> ChatConnection.PRESENCE_RETRY_MS
        chat == null -> null
        else -> (ChatConnection.HEARTBEAT_MS - (now - sentAt)).coerceIn(1, ChatConnection.HEARTBEAT_MS)
    }
}

/** How long to wait before the next try. Pure, so it is tested without a socket. */
object ReconnectPolicy {
    const val MIN_WAIT_MS = 1_000L
    /** While HQ is starting or has said it is restarting it is worth asking often: 1, 2, 4, 8 s. */
    const val STARTING_CAP_MS = 8_000L
    const val MAX_WAIT_MS = 15_000L

    fun cap(soon: Boolean): Long = if (soon) STARTING_CAP_MS else MAX_WAIT_MS

    fun next(wait: Long, soon: Boolean): Long = minOf(wait * 2, cap(soon))

    /** The wait itself, give or take a fifth, so devices that dropped together do not all return in the same instant. [roll] is 0 until 1. */
    fun delayFor(wait: Long, soon: Boolean, roll: Double): Long = (minOf(wait, cap(soon)) * (0.8 + 0.4 * roll)).toLong()
}

/** HQ's `system:restarting` frame: it is about to go and expects to be back within `expected_secs`. */
object RestartNotice {
    private const val DEFAULT_SECS = 20L
    private const val MAX_SECS = 600L
    /** A restart that runs a little over is still a restart. */
    private const val GRACE_SECS = 10L

    /** The clock time until which HQ counts as restarting, or null for any other frame. */
    fun until(frame: String, nowMs: Long): Long? {
        if (!frame.contains("\"system:restarting\"")) return null
        val json = try { JSONObject(frame) } catch (e: org.json.JSONException) { return null }
        if (json.optString("type") != "system:restarting") return null
        return nowMs + (json.optLong("expected_secs", DEFAULT_SECS).coerceIn(1, MAX_SECS) + GRACE_SECS) * 1_000
    }
}

/**
 * One web socket to the local hq that stays up: a fresh single-use ticket for every connection and a
 * growing wait between attempts. Every chat's events arrive here, so readers filter by thread.
 */
class ChatConnection(private val client: HqClient, private val scope: CoroutineScope) {
    private val _events = MutableSharedFlow<ChatEvent>(extraBufferCapacity = EVENT_BUFFER)
    val events: SharedFlow<ChatEvent> = _events
    private val _connected = MutableStateFlow(false)
    val connected: StateFlow<Boolean> = _connected

    @Volatile private var socket: WebSocket? = null

    /** Looks at each raw frame before it is read, for the few that mean "something changed" (see [ChangeFrames]). Set once, by [HqServices]. */
    @Volatile var onFrame: ((String) -> Unit)? = null

    /** Cuts the current wait short; one pending kick is as good as many. Declared before [init], which starts the loop that reads it. */
    private val kicks = Channel<Unit>(Channel.CONFLATED)

    @Volatile private var restartingUntil = 0L

    /** True while HQ has said it is restarting and the socket has not been back since. */
    fun restarting(nowMs: Long = System.currentTimeMillis()): Boolean = nowMs < restartingUntil

    /** Whether HQ is up but not answering yet, which makes the waits shorter. Set once, by [HqServices]. */
    @Volatile var hqStarting: () -> Boolean = { false }

    /** HQ may be back (it answered health, the network returned, the screen came on): try now instead of waiting out the backoff. */
    fun kick() {
        if (!_connected.value) kicks.trySend(Unit)
    }

    init {
        scope.launch { keepConnected() }
        scope.launch { keepPresence() }
        // Unlocking or locking the app tells the open socket at once: a Private chat's frames reach it only while unlocked.
        AppLock.onTokenChange { write(AppLock.unlockFrame()) }
    }

    /** False when there is no open socket, so the caller can keep the message as a draft. */
    fun sendChat(content: String, threadId: String?, clientId: String, replaceFrom: String? = null, files: List<Attachment> = emptyList(), source: String? = null, marks: SendMarks = SendMarks(), screen: ScreenShare? = null, shared: String? = null): Boolean =
        write(chatFrame(content, threadId, clientId, replaceFrom, files, source, marks = marks, screen = screen, shared = shared))

    fun stop(threadId: String): Boolean = write(JSONObject().put("type", "stop").put("thread_id", threadId))

    /** Send now: HQ ends the running reply as Stop does and answers the message it was holding at once. */
    fun sendNow(threadId: String): Boolean = write(JSONObject().put("type", "send_now").put("thread_id", threadId))

    /** Asks HQ for the reply so far on [threadId]; it answers with a `reply_so_far` event. */
    fun resume(threadId: String): Boolean = write(JSONObject().put("type", "resume").put("thread_id", threadId))

    private fun write(frame: JSONObject): Boolean = socket?.send(frame.toString()) ?: false

    /**
     * Tells HQ which chat this phone has in front of the owner, so a reply read here does not also buzz the laptop, and the other way
     * round, and so a topic whose answer was seen stops saying it has a new one. A change goes out at once: a chat opened and left
     * within a moment was still seen. A phone that keeps looking repeats it, because HQ believes a device for 45 seconds.
     */
    private suspend fun keepPresence() {
        var last: String? = null
        var sentAt = 0L
        while (true) {
            val chat = AppVisibility.chatInFront.first()
            val now = System.currentTimeMillis()
            if (PresenceRules.shouldSend(chat, last, sentAt, now)) {
                if (write(presenceFrame(chat))) {
                    last = chat
                    sentAt = now
                } else if (chat == null && socket == null) {
                    // No socket to tell: HQ has dropped this phone's presence with it, so there is nothing left to retract.
                    last = null
                }
            }
            val moved: suspend () -> Unit = { AppVisibility.chatInFront.first { it != chat } }
            val rest = PresenceRules.restMs(chat, last, sentAt, now)
            if (rest == null) moved() else withTimeoutOrNull(rest) { moved() }
        }
    }

    /** Set when the current attempt got as far as an open socket, so a later drop retries quickly instead of at the longest wait. */
    @Volatile private var opened = false
    @Volatile private var openedAt = 0L

    private suspend fun keepConnected() {
        var wait = ReconnectPolicy.MIN_WAIT_MS
        while (true) {
            // A kick from before this attempt is answered by it; one that arrives during it shortens the wait after it.
            kicks.tryReceive()
            val closed = CompletableDeferred<Boolean>()
            opened = false
            try {
                val ticket = client.wsTicket()
                socket = client.openSocket(ticket, listener(closed))
                closed.await()
                if (opened && System.currentTimeMillis() - openedAt >= STABLE_OPEN_MS) wait = ReconnectPolicy.MIN_WAIT_MS
            } catch (e: HqUnavailable) {
                // hq is down or still starting; the wait below is the retry.
            } catch (e: IllegalStateException) {
                // The sealed token could not be opened yet.
            }
            socket = null
            _connected.value = false
            val soon = hqStarting() || restarting()
            val kicked = withTimeoutOrNull(ReconnectPolicy.delayFor(wait, soon, Math.random())) { kicks.receive() } != null
            wait = if (kicked) ReconnectPolicy.MIN_WAIT_MS else ReconnectPolicy.next(wait, soon)
        }
    }

    private val missed = AtomicBoolean(false)

    /**
     * Hands an event to whoever listens. When a reader is so far behind that there is no room, the event is lost to it: it is then told so once,
     * as HQ tells a slow socket, and reads the chat again instead of keeping a reply with a hole in it.
     */
    private fun deliver(event: ChatEvent) {
        if (_events.tryEmit(event)) return
        if (missed.compareAndSet(false, true)) scope.launch {
            _events.emit(ChatEvent.Lagged(0))
            missed.set(false)
        }
    }

    private fun listener(closed: CompletableDeferred<Boolean>) = object : WebSocketListener() {
        override fun onOpen(webSocket: WebSocket, response: Response) {
            opened = true
            openedAt = System.currentTimeMillis()
            restartingUntil = 0L
            webSocket.send(AppLock.unlockFrame().toString())
            _connected.value = true
        }

        override fun onMessage(webSocket: WebSocket, text: String) {
            RestartNotice.until(text, System.currentTimeMillis())?.let { restartingUntil = it }
            onFrame?.invoke(text)
            ChatEvent.parse(text)?.let { deliver(it) }
            if (AppLock.isLockedRefusal(text)) AppLock.locked()
        }

        override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
            closed.complete(true)
        }

        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
            closed.complete(false)
        }
    }

    companion object {
        /**
         * The chat frame. `device` is the phone's own zone and clock for this turn only: HQ offers device tools such as
         * calendar creation only when it is present, and drops it when the clock is far from its own. `via` marks the message
         * as written on the phone, so the one chat can say so; it grants nothing.
         */
        fun chatFrame(
            content: String, threadId: String?, clientId: String, replaceFrom: String?, files: List<Attachment>, source: String?,
            marks: SendMarks = SendMarks(), screen: ScreenShare? = null, shared: String? = null,
            zone: String = java.time.ZoneId.systemDefault().id, nowUtc: java.time.Instant = java.time.Instant.now(),
        ): JSONObject = JSONObject().put("type", "chat").put("content", content).put("thread_id", threadId ?: JSONObject.NULL).put("client_id", clientId)
            .put("via", "android")
            .put("attachments", JSONArray((files + listOfNotNull(screen?.picture)).map { JSONObject().put("name", it.name).put("path", it.path).put("mime", it.mime).put("size", it.size) }))
            .put("device", JSONObject().put("tz", zone).put("now_utc", nowUtc.toString()))
            .apply { replaceFrom?.let { put("replace_from", it) }; source?.let { put("source", it) } }
            .apply { marks.replyTo?.let { put("reply_to", it) }; if (marks.offRecord) put("off_record", true) }
            .apply { marks.topic?.let { put("topic", it) }; if (marks.confirmDrop) put("confirm_drop", true); if (marks.newStream) put("new_stream", true) }
            .apply { shared?.let { put("shared", JSONObject().apply { if (it.isNotBlank()) put("app", it) }) } }
            .apply { screen?.let { put("screen", JSONObject().put("app", it.app).apply { if (it.text.isNotBlank()) put("text", it.text) }.apply { if (it.picture != null) put("picture", true) }) } }

        /** One id for this run of the app; never shown, never stored. */
        private val CLIENT_ID = "android-" + java.util.UUID.randomUUID().toString().take(8)

        /** The presence frame: this phone shows [chat] ([AppVisibility.MAIN_CHAT] or a topic chat's thread), or no chat any more. */
        fun presenceFrame(chat: String?, client: String = CLIENT_ID): JSONObject =
            JSONObject().put("type", "presence").put("client", client).put("looking", chat != null).put("chats", JSONArray(listOfNotNull(chat)))

        internal const val HEARTBEAT_MS = 20_000L
        internal const val PRESENCE_RETRY_MS = 3_000L
        private const val EVENT_BUFFER = 512
        /** A connection that lasted this long was a working one; a shorter one keeps the growing wait. */
        private const val STABLE_OPEN_MS = 5_000L
    }
}

/**
 * The frames that mean hq's state moved while the app may be in the background: a place changed (inbox, notes, helpers, budget,
 * settings), the notification counts moved, or a reply ended (a turn is where reminders and questions are made). The alert loop
 * looks at once on one of these and otherwise waits for its own long turn.
 */
object ChangeFrames {
    private const val SHORT_FRAME = 600

    fun wakesAlerts(frame: String): Boolean =
        frame.length < SHORT_FRAME && (frame.contains(":change\"") || frame.contains("\"notification:badge_count\"") || frame.contains("\"turn_end\""))

    /** The frames that mean something waiting on the owner arrived, changed or was answered, so the inbox is read again. */
    fun movesInbox(frame: String): Boolean = frame.length < SHORT_FRAME &&
        (frame.contains("\"inbox:change\"") || frame.contains("\"notification:badge_count\"") || frame.contains("\"notification:resolved\""))
}
