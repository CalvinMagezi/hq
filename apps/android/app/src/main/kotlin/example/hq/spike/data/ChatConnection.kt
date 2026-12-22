package example.hq.spike.data

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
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
)

/** When the phone tells HQ it is looking at the chat, and when it has nothing to say. */
object PresenceRules {
    /** A change goes out at once, and a phone that keeps looking repeats it, because HQ believes a device for 45 seconds. */
    fun shouldSend(looking: Boolean, last: Boolean, sentAt: Long, now: Long): Boolean =
        looking != last || (looking && now - sentAt >= ChatConnection.HEARTBEAT_MS)

    /** True when the screen is away and HQ was already told the phone is not looking: only the screen coming back changes that. */
    fun restsWhileAway(visible: Boolean, last: Boolean): Boolean = !visible && !last
}

/**
 * One web socket to the local hq that stays up: a fresh single-use ticket for every connection and a
 * growing wait between attempts. Every chat's events arrive here, so readers filter by thread.
 */
class ChatConnection(private val client: HqClient, scope: CoroutineScope) {
    private val _events = MutableSharedFlow<ChatEvent>(extraBufferCapacity = EVENT_BUFFER)
    val events: SharedFlow<ChatEvent> = _events
    private val _connected = MutableStateFlow(false)
    val connected: StateFlow<Boolean> = _connected

    @Volatile private var socket: WebSocket? = null

    /** Looks at each raw frame before it is read, for the few that mean "something changed" (see [ChangeFrames]). Set once, by [HqServices]. */
    @Volatile var onFrame: ((String) -> Unit)? = null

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
     * Tells HQ whether this phone shows the chat, so a reply the owner reads here does not also buzz the laptop, and the other way
     * round. A change goes out at once and a phone that keeps looking repeats it, because HQ believes a device for 45 seconds.
     */
    private suspend fun keepPresence() {
        var last = false
        var sentAt = 0L
        while (true) {
            // Screen away and "not looking" already told: nothing can change until the app is in front again, so the loop sleeps
            // instead of waking every few seconds all night.
            if (PresenceRules.restsWhileAway(AppVisibility.visible, last)) {
                AppVisibility.onScreen.first { it }
                continue
            }
            val looking = AppVisibility.visible && AppVisibility.inChat
            val now = System.currentTimeMillis()
            if (PresenceRules.shouldSend(looking, last, sentAt, now)) {
                if (write(presenceFrame(looking))) {
                    last = looking
                    sentAt = now
                } else if (!looking && socket == null) {
                    // No socket to tell: HQ has dropped this phone's presence with it, so there is nothing left to retract.
                    last = false
                }
            }
            delay(PRESENCE_WATCH_MS)
        }
    }

    /** Set when the current attempt got as far as an open socket, so a later drop retries quickly instead of at the longest wait. */
    @Volatile private var opened = false
    @Volatile private var openedAt = 0L

    private suspend fun keepConnected() {
        var wait = MIN_WAIT_MS
        while (true) {
            val closed = CompletableDeferred<Boolean>()
            opened = false
            try {
                val ticket = client.wsTicket()
                socket = client.openSocket(ticket, listener(closed))
                closed.await()
                if (opened && System.currentTimeMillis() - openedAt >= STABLE_OPEN_MS) wait = MIN_WAIT_MS
            } catch (e: HqUnavailable) {
                // hq is down or still starting; the wait below is the retry.
            } catch (e: IllegalStateException) {
                // The sealed token could not be opened yet.
            }
            socket = null
            _connected.value = false
            delay(wait)
            wait = minOf(wait * 2, MAX_WAIT_MS)
        }
    }

    private fun listener(closed: CompletableDeferred<Boolean>) = object : WebSocketListener() {
        override fun onOpen(webSocket: WebSocket, response: Response) {
            opened = true
            openedAt = System.currentTimeMillis()
            webSocket.send(AppLock.unlockFrame().toString())
            _connected.value = true
        }

        override fun onMessage(webSocket: WebSocket, text: String) {
            onFrame?.invoke(text)
            ChatEvent.parse(text)?.let { _events.tryEmit(it) }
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
            .apply { marks.topic?.let { put("topic", it) }; if (marks.confirmDrop) put("confirm_drop", true) }
            .apply { shared?.let { put("shared", JSONObject().apply { if (it.isNotBlank()) put("app", it) }) } }
            .apply { screen?.let { put("screen", JSONObject().put("app", it.app).apply { if (it.text.isNotBlank()) put("text", it.text) }.apply { if (it.picture != null) put("picture", true) }) } }

        /** One id for this run of the app; never shown, never stored. */
        private val CLIENT_ID = "android-" + java.util.UUID.randomUUID().toString().take(8)

        /** The presence frame: this phone shows the chat, or stopped. It names the device, never the chat. */
        fun presenceFrame(looking: Boolean, client: String = CLIENT_ID): JSONObject =
            JSONObject().put("type", "presence").put("client", client).put("looking", looking)

        internal const val HEARTBEAT_MS = 20_000L
        private const val PRESENCE_WATCH_MS = 3_000L
        private const val EVENT_BUFFER = 512
        private const val MIN_WAIT_MS = 1_000L
        private const val MAX_WAIT_MS = 15_000L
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
