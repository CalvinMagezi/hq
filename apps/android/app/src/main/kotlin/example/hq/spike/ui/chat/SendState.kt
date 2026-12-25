package example.hq.spike.ui.chat

/**
 * Sending and Not sent are a message this phone sent now. The Wait states are a message held on the phone: offline, behind a reply
 * still running in this chat, or next to go. Refused is one HQ would not take; Waited one held for 24 hours.
 */
enum class SendStatus { Sending, NotSent, WaitOffline, WaitReply, WaitNext, Refused, Waited, SteerWaiting, SteerUsed }

/**
 * Pure rules for per-message send state:
 * - Every user message with [UiMessage.notSent] keeps "Not sent" + "Try again".
 * - "Sending…" shows only under the last user message.
 */
object MessageSendState {
    fun statusFor(messages: List<UiMessage>, messageId: String, offline: Boolean = false, running: Boolean = false): SendStatus? {
        val msg = messages.firstOrNull { it.id == messageId && it.speaker == Speaker.User } ?: return null
        if (msg.queued) return when {
            msg.refused != null -> SendStatus.Refused
            msg.waited -> SendStatus.Waited
            offline -> SendStatus.WaitOffline
            // A new job does not wait for the reply that is running.
            running && !msg.newStream -> SendStatus.WaitReply
            else -> SendStatus.WaitNext
        }
        if (msg.steer == Steer.Waiting) return SendStatus.SteerWaiting
        if (msg.steer == Steer.Used) return SendStatus.SteerUsed
        if (msg.notSent) return SendStatus.NotSent
        val lastSent = messages.lastOrNull { it.speaker == Speaker.User }
        return if (msg.sending && lastSent?.id == messageId) SendStatus.Sending else null
    }

    /** Flips every in-flight local send to notSent when the socket drops. */
    fun failInFlight(messages: List<UiMessage>): List<UiMessage> =
        messages.map { if (it.speaker == Speaker.User && it.sending) it.copy(sending = false, notSent = true) else it }

    /** Keeps only local unsent/in-flight messages that HQ has not already saved under [UiMessage.clientId] or id. */
    fun unsavedLocals(localMessages: List<UiMessage>, savedFromServer: List<UiMessage>): List<UiMessage> {
        val savedIds = savedFromServer.mapTo(HashSet()) { it.id }
        val savedClientIds = savedFromServer.mapNotNullTo(HashSet()) { it.clientId }
        return localMessages.filter { m -> m.id.startsWith("local-") && m.id !in savedIds && m.id !in savedClientIds }
    }

    /**
     * [messages] with the phone's waiting ones for this chat at the end, in the order written. A waiting copy that left the outbox
     * was sent (it shows Sending until HQ's saved copy replaces it, see [ChatReducer]) unless the owner removed it ([removedIds]).
     */
    fun withQueued(messages: List<UiMessage>, waiting: List<UiMessage>, removedIds: Set<String>): List<UiMessage> {
        val waitingIds = waiting.mapTo(HashSet()) { it.id }
        val kept = messages.filter { !(it.queued && it.id in removedIds) && it.id !in waitingIds }
            .map { if (it.queued) it.copy(queued = false, refused = null, waited = false, sending = true) else it }
        return kept + waiting
    }

    /** Transitions a notSent message to sending=true, notSent=false once; returns null if already sending or sent. */
    fun beginRetry(messages: List<UiMessage>, messageId: String): Pair<List<UiMessage>, UiMessage?> {
        val msg = messages.firstOrNull { it.id == messageId && it.speaker == Speaker.User }
        if (msg == null || !msg.notSent || msg.sending) return messages to null
        val updated = messages.map { if (it.id == messageId) it.copy(sending = true, notSent = false) else it }
        return updated to msg
    }

    /** True when [saved] is HQ's copy of the question [asked] here, by its words: HQ gives the saved copy its own id. */
    fun isSame(asked: String, saved: UiMessage): Boolean = saved.speaker == Speaker.User && saved.text.trim() == asked.trim()

    /** When a rejected send had truncated a tail for edit/regenerate, reload the thread to restore it. */
    fun shouldReloadOnReject(replacedId: String?, threadId: String?): Boolean =
        replacedId != null && threadId != null
}
