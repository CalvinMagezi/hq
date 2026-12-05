package example.hq.spike.ui.chat

import android.app.Application
import androidx.annotation.StringRes
import example.hq.spike.R
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.TopicActionResult
import example.hq.spike.data.TopicError
import example.hq.spike.data.undoTopicEvent
import java.util.UUID
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * What the owner does to topics: every change is one request with its own `client_op_id`, answered by a line at the bottom that says what
 * happened and offers Undo when the server gave an event for it (docs/TOPICS_CONTRACT.md, actions). A refusal is said in words, never as a code.
 */
class TopicActions(
    private val app: Application,
    private val client: HqClient,
    private val state: MutableStateFlow<ChatUiState>,
    private val scope: CoroutineScope,
    /** Reads what is drawn again, after a change. */
    private val refresh: () -> Unit,
) {
    private fun say(text: String, undo: Long? = null) =
        state.update { it.copy(notice = Notice(text, action = undo?.let { app.getString(R.string.undo) }, undoTopic = undo)) }

    /**
     * Runs one action and tells the owner what came of it: [done] words it for the line, with Undo when the answer carries an event.
     * [onDone] runs after a success (closing a sheet, leaving selection mode).
     */
    fun act(done: (TopicActionResult) -> String, onDone: () -> Unit = {}, onFail: () -> Unit = {}, run: suspend (opId: String) -> TopicActionResult) {
        scope.launch {
            try {
                val result = run(UUID.randomUUID().toString())
                onDone()
                say(done(result), result.undoEvent)
                refresh()
            } catch (e: HqUnavailable) {
                onFail()
                say(app.getString(errorWords(e)))
            }
        }
    }

    /** Undo from the line at the bottom. A refusal ("something else touched these topics since") is said as it is. */
    fun undo(eventId: Long) {
        scope.launch {
            try {
                client.undoTopicEvent(eventId)
                say(app.getString(R.string.topic_undone))
                refresh()
            } catch (e: HqUnavailable) {
                say(app.getString(errorWords(e)))
            }
        }
    }

    /**
     * Undo on the fold line: every fold of this return goes back, each by its own event, so each can be refused on its own. What could be
     * undone is; the line goes when any came back.
     */
    fun undoFolds() {
        val s = state.value
        val away = s.topics.away ?: return
        val events = TopicAway.folds(s.topics.items, away.leftAt, away.now)?.takeIf { it.undoable }?.undoEvents ?: return
        if (away.busy) return
        state.update { it.copy(topics = it.topics.copy(away = away.copy(busy = true))) }
        scope.launch {
            var back = 0
            var refused: HqUnavailable? = null
            for (id in events) {
                try {
                    client.undoTopicEvent(id)
                    back++
                } catch (e: HqUnavailable) {
                    if (refused == null) refused = e
                }
            }
            state.update { st -> st.copy(topics = st.topics.copy(away = if (back > 0) null else st.topics.away?.copy(busy = false))) }
            refused?.let { say(app.getString(errorWords(it))) }
            if (back > 0 && refused == null) say(app.getString(R.string.topic_undone))
            if (back > 0) refresh()
        }
    }

    /** The app came to the front: [leftAt] is when it last went away. The fold line is drawn when it was a while ago. */
    fun returned(leftAt: Long?, now: Long) {
        state.update { it.copy(topics = it.topics.copy(away = leftAt?.takeIf { l -> now - l >= TopicAway.MIN_MS }?.let { l -> AwayReturn(l, now) })) }
    }

    companion object {
        /** The words for a refused action. A code this app does not know gets the plain line, never the code. */
        @StringRes
        fun errorWords(e: HqUnavailable?): Int = when (e?.let { TopicError.of(it) }) {
            TopicError.BadName -> R.string.topic_err_bad_name
            TopicError.BadMessages -> R.string.topic_err_bad_messages
            TopicError.TopicsOff -> R.string.topic_err_topics_off
            TopicError.UnknownTopic -> R.string.topic_err_unknown_topic
            TopicError.UnknownMessage -> R.string.topic_err_unknown_message
            TopicError.SameTopic -> R.string.topic_err_same_topic
            TopicError.Changed -> R.string.topic_err_changed
            TopicError.AlreadyUndone -> R.string.topic_err_already_undone
            TopicError.BadPath -> R.string.topic_err_bad_path
            TopicError.UnknownNote -> R.string.topic_err_unknown_note
            else -> R.string.topic_err_generic
        }
    }
}
