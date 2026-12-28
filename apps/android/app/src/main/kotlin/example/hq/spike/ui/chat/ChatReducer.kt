package example.hq.spike.ui.chat

import example.hq.spike.data.ChatEvent
import example.hq.spike.ui.chat.blocks.Attachment
import java.time.Instant

/** Applies one server event to the open chat. Pure, so the rules can be tested without a phone. */
object ChatReducer {
    /** The server's newest page in place, keeping older pages already loaded when they join up, so a reload never moves someone reading them. */
    fun mergeLatest(current: List<UiMessage>, latest: List<UiMessage>, pageWasFull: Boolean): List<UiMessage> {
        val join = if (pageWasFull && latest.isNotEmpty()) current.indexOfFirst { it.id == latest.first().id } else -1
        return keepSame(current, if (join > 0) current.take(join) + latest else latest)
    }

    /**
     * [next] with every message that equals the one already held under its id replaced by that very object, and the held list itself when
     * nothing changed. A reload after each reply otherwise makes a new object of every message, and the screen draws them all again.
     */
    fun keepSame(held: List<UiMessage>, next: List<UiMessage>): List<UiMessage> {
        if (held.isEmpty()) return next
        val byId = HashMap<String, UiMessage>(held.size * 2)
        for (m in held) byId[m.id] = m
        var changed = held.size != next.size
        val out = ArrayList<UiMessage>(next.size)
        for (m in next) {
            val old = byId[m.id]
            if (old != null && old == m) out += old else { out += m; changed = true }
        }
        return if (changed) out else held
    }

    fun apply(state: ChatUiState, event: ChatEvent, pendingClientIds: Set<String>): ChatUiState = when (event) {
        is ChatEvent.TurnStart -> turnStart(state, event, pendingClientIds)
        is ChatEvent.Titled -> if (event.threadId == state.threadId) state.copy(title = event.title) else state
        is ChatEvent.SteerAccepted -> steerAccepted(state, event)
        is ChatEvent.SteerApplied -> steerApplied(state, event)
        is ChatEvent.StreamUpdate -> streamUpdate(state, event)
        is ChatEvent.ReplySoFar -> replySoFar(state, event)
        is ChatEvent.Starred -> if (event.threadId == state.threadId) state.copy(messages = state.messages.map { if (it.id == event.messageId) it.copy(starred = event.starredAt != null) else it }) else state
        else -> if (event.threadOf() != null && event.threadOf() == state.threadId) reply(state, event) else state
    }

    /** HQ holds a message sent while it works: this phone's copy (or another device's, added here) says so. The reply is untouched. */
    private fun steerAccepted(state: ChatUiState, e: ChatEvent.SteerAccepted): ChatUiState {
        if (e.threadId == null || e.threadId != state.threadId || e.clientId == null) return state
        val mine = state.messages.any { it.id == e.clientId }
        val messages = if (mine) state.messages.map { if (it.id == e.clientId) it.copy(steer = Steer.Waiting, queued = false) else it }
        else state.messages + UiMessage(e.clientId, Speaker.User, e.content, createdAt = Instant.now().toString(), steer = Steer.Waiting)
        return state.copy(messages = messages)
    }

    /** HQ used it in the reply it is writing: the saved copy replaces the waiting one, and the live reply goes on as it was. */
    private fun steerApplied(state: ChatUiState, e: ChatEvent.SteerApplied): ChatUiState {
        val saved = e.userMessage ?: return state
        if (e.threadId == null || e.threadId != state.threadId) return state
        val copy = UiMessage.saved(saved.id, Speaker.User, saved.content, createdAt = saved.createdAt, marks = Marks(saved.replyTo, saved.starredAt != null, saved.offRecord)).copy(steer = Steer.Used)
        val held = state.messages.any { it.id == e.clientId }
        val messages = when {
            held -> state.messages.map { if (it.id == e.clientId) copy else it }.distinctBy { it.id }
            state.messages.none { it.id == saved.id } -> state.messages + copy
            else -> state.messages
        }
        return state.copy(messages = messages)
    }

    /**
     * A job beside the chat started or changed: its card goes on the message that started it, and its answer is added when it comes.
     * The reply being written here is left as it is.
     */
    private fun streamUpdate(state: ChatUiState, e: ChatEvent.StreamUpdate): ChatUiState {
        if (state.job?.threadId == e.mark.threadId) return state.copy(job = e.mark)
        if (e.threadId == null || e.threadId != state.threadId) return state
        // The frame does not say who started the job, the saved message does.
        var messages = state.messages.map { if (it.id == e.messageId) it.copy(stream = e.mark.copy(started = it.stream?.started == true)) else it }
        e.userMessage?.let { saved ->
            val copy = UiMessage.saved(saved.id, Speaker.User, saved.content, createdAt = saved.createdAt, marks = Marks(saved.replyTo, saved.starredAt != null, saved.offRecord), stream = e.mark)
            messages = when {
                messages.any { it.id == saved.id } -> messages.filterNot { it.id == e.clientId }
                messages.any { it.id == e.clientId } -> messages.map { if (it.id == e.clientId) copy else it }
                else -> messages + copy
            }
        }
        e.reply?.let { r ->
            if (messages.none { it.id == r.id }) messages = messages + UiMessage.saved(r.id, Speaker.Reply, r.content, r.tools, r.createdAt, replyFiles = r.files.map { Attachment(it.name, it.path, it.mime, it.size, it.note, it.fidelity) }, marks = Marks(r.replyTo, r.starredAt != null, r.offRecord), quickReplies = r.quickReplies, quickKind = r.quickKind, taint = r.taint, stream = r.stream ?: e.mark)
        }
        return state.copy(messages = messages)
    }

    /**
     * HQ's answer to "what has this reply said so far", asked when the phone joins a reply part way (a chat opened, a socket that came back).
     * It is the whole text, so it takes the place of what is shown; the words that follow are added to it as usual. When no reply is
     * running, what is shown stays until the caller has read the saved one, so a finished reply never blinks out.
     */
    private fun replySoFar(state: ChatUiState, e: ChatEvent.ReplySoFar): ChatUiState {
        if (!e.running || e.threadId == null || e.threadId != state.threadId) return state
        return state.copy(live = (state.live ?: LiveReply()).copy(text = e.content), failed = false)
    }

    private fun turnStart(state: ChatUiState, e: ChatEvent.TurnStart, pending: Set<String>): ChatUiState {
        val mine = e.clientId != null && e.clientId in pending
        val here = e.threadId != null && (e.threadId == state.threadId || (state.threadId == null && mine))
        if (!here) return state
        val saved = e.userMessage?.let { UiMessage.saved(it.id, Speaker.User, it.content, createdAt = it.createdAt, marks = Marks(it.replyTo, it.starredAt != null, it.offRecord)) }
        // An edit made in another tab or on another device replaced a question and what followed it.
        val base = if (!mine && e.replaceFrom != null) state.messages.takeWhile { it.id != e.replaceFrom } else state.messages
        val messages = when {
            // A message that waited on the phone may have left the list just before HQ's copy arrived: the saved copy is added then.
            mine && saved != null && base.none { it.id == e.clientId } -> if (base.none { it.id == saved.id }) base + saved else base
            mine && saved != null -> base.map { if (it.id == e.clientId) saved else it }.distinctBy { it.id }
            saved != null && base.none { it.id == saved.id } -> base + saved
            else -> base
        }
        return state.copy(threadId = e.threadId, messages = messages, live = LiveReply(), failed = false, replyCompletedInSession = false)
    }

    private fun reply(state: ChatUiState, event: ChatEvent): ChatUiState {
        // A turn_end with no turn running here is a message the server posted (a helper's update): the caller reloads the chat.
        if (event is ChatEvent.TurnEnd && state.live == null) return state
        val live = state.live ?: LiveReply()
        return when (event) {
            is ChatEvent.Text -> state.copy(live = live.copy(text = live.text + event.text))
            is ChatEvent.ToolStarted -> state.copy(
                live = live.copy(steps = live.steps + LiveStep(event.step, false)),
            )
            is ChatEvent.ToolFinished -> state.copy(
                live = live.copy(steps = live.steps.map { if (it.id == event.toolCallId) it.copy(done = true) else it }),
            )
            is ChatEvent.AdvisorStarted -> state.copy(
                live = live.copy(advising = live.advising.filter { it.callId != event.running.callId } + event.running),
            )
            is ChatEvent.AdvisorFinished -> state.copy(
                live = live.copy(
                    advising = live.advising.filter { it.callId != event.advice.callId },
                    advice = if (live.advice.any { it.callId == event.advice.callId }) {
                        live.advice.map { if (it.callId == event.advice.callId) event.advice else it }
                    } else {
                        live.advice + event.advice
                    },
                ),
            )
            is ChatEvent.TurnEnd -> finish(state, live, event)
            is ChatEvent.Failed -> state.copy(failed = true)
            else -> state
        }
    }

    private fun finish(state: ChatUiState, live: LiveReply, e: ChatEvent.TurnEnd): ChatUiState {
        val steps = live.steps.map { it.step }
        val empty = live.text.isBlank() && steps.isEmpty()
        // HQ's reply to an off-the-record message is off the record too; the saved copy that replaces this one says so as well.
        val offRecord = state.messages.lastOrNull { it.speaker == Speaker.User }?.offRecord == true
        val message = UiMessage(e.messageId ?: "reply-${state.messages.size}", Speaker.Reply, live.text, steps, createdAt = Instant.now().toString(), offRecord = offRecord, advice = live.advice)
        val added = !empty && state.messages.none { it.id == message.id }
        return state.copy(
            // The next message written while HQ replies starts from the usual choice again.
            live = null, besideChosen = null,
            messages = if (added) state.messages + message else state.messages,
            failed = state.failed || (empty && !e.stopped),
            replyCompletedInSession = state.replyCompletedInSession || (!empty && !e.stopped),
        )
    }

    private fun ChatEvent.threadOf(): String? = when (this) {
        is ChatEvent.Text -> threadId
        is ChatEvent.Reasoning -> threadId
        is ChatEvent.ToolStarted -> threadId
        is ChatEvent.ToolProgress -> threadId
        is ChatEvent.ToolFinished -> threadId
        is ChatEvent.AdvisorStarted -> threadId
        is ChatEvent.AdvisorFinished -> threadId
        is ChatEvent.TurnEnd -> threadId
        is ChatEvent.Failed -> threadId
        else -> null
    }
}
