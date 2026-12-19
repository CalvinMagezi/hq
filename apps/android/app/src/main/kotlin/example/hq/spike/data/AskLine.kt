package example.hq.spike.data

import android.content.Context
import example.hq.spike.voice.MainChat
import org.json.JSONObject

/**
 * An answered ask can carry a sentence for the owner's own chat message: the reply to the answer may add `send` (the sentence)
 * and `refused` (why the answer was kept but nothing was done). A night ask starts work this way: the owner picked "start the
 * night", so the chat says so in the owner's name. Every place an answer can be given (the card, the notice button and its typed
 * reply, the Today widget, the watch) reads the reply here and sends the sentence once, so they cannot drift.
 */
object AskLine {
    /** A sentence longer than this is not a sentence; it is cut rather than sent whole. */
    const val MAX = 1000

    /** [send] is what goes to the chat, [refused] what to tell the owner instead; each null when the reply held none. When both come, [refused] wins and nothing is sent. */
    class Line(val send: String?, val refused: String?) {
        val toSend: String? get() = if (refused == null) send else null
    }

    val NONE = Line(null, null)

    /** The reply's two fields, trimmed and bounded. Anything that is not a JSON object with text in them is no line. */
    fun parse(body: String?): Line {
        if (body.isNullOrBlank()) return NONE
        val o = try { JSONObject(body) } catch (e: org.json.JSONException) { return NONE }
        return Line(clean(o, "send"), clean(o, "refused"))
    }

    private fun clean(o: JSONObject, key: String): String? {
        if (o.isNull(key)) return null
        val v = o.opt(key) as? String ?: return null
        return v.trim().takeIf { it.isNotEmpty() }?.take(MAX)
    }

    /**
     * The same ask always makes the same client id, and HQ drops a repeated one, so a sentence that is queued twice (a retried
     * answer, two places) still lands once in the chat.
     */
    fun clientId(askId: String): String = "local-ask-$askId"

    /** What happened to the sentence. */
    enum class Sent {
        /** The reply held no sentence. */
        Nothing,

        /** Waiting in the chat's outbox: it goes as soon as the chat is up, and survives the process ending. */
        Queued,

        /** The server said it would not do what was asked, and said why. */
        Refused,

        /** HQ named no main chat, or the outbox is full: the sentence is in neither place. */
        NotSent,
    }

    /** Holds [text] for the one chat. A null [threadId] is no chat: a sentence is never put in a new one. */
    fun queue(box: ChatOutbox, threadId: String?, askId: String, text: String, nowMs: Long): Sent {
        if (threadId == null) return Sent.NotSent
        return if (box.add(ChatOutbox.Entry(clientId(askId), threadId, text, text, emptyList(), nowMs)) == ChatOutbox.Added.Ok) Sent.Queued else Sent.NotSent
    }

    /**
     * Sends what an answer's reply carried: finds the one main chat (the last known one when HQ is slow), puts the sentence in the
     * outbox and starts it going. Never throws: a failure is [Sent.NotSent], and the answer itself stands.
     */
    suspend fun deliver(c: Context, askId: String, line: Line): Sent {
        if (line.refused != null) return Sent.Refused
        val text = line.toSend ?: return Sent.Nothing
        return try {
            val services = HqServices.get(c)
            val thread = MainChat.lookup(c, services.client)
            queue(services.chatOutbox, thread, askId, text, System.currentTimeMillis()).also { if (it == Sent.Queued) services.chatSender.pump() }
        } catch (e: kotlin.coroutines.cancellation.CancellationException) {
            throw e
        } catch (e: Exception) {
            Sent.NotSent
        }
    }
}
