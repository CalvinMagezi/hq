package example.hq.spike.ui.chat

import example.hq.spike.R
import example.hq.spike.data.HqUnavailable
import org.junit.Assert.assertEquals
import org.junit.Test

class TopicActionsTest {
    private fun refused(code: String?) = HqUnavailable("HTTP 400", status = 400, serverMessage = code)

    @Test fun everyCodeTheServerSendsHasItsOwnSentence() {
        assertEquals(R.string.topic_err_bad_name, TopicActions.errorWords(refused("bad_name")))
        assertEquals(R.string.topic_err_bad_messages, TopicActions.errorWords(refused("bad_messages")))
        assertEquals(R.string.topic_err_topics_off, TopicActions.errorWords(refused("topics_off")))
        assertEquals(R.string.topic_err_unknown_topic, TopicActions.errorWords(refused("unknown_topic")))
        assertEquals(R.string.topic_err_unknown_message, TopicActions.errorWords(refused("unknown_message")))
        assertEquals(R.string.topic_err_same_topic, TopicActions.errorWords(refused("same_topic")))
        assertEquals(R.string.topic_err_changed, TopicActions.errorWords(refused("changed")))
        assertEquals(R.string.topic_err_already_undone, TopicActions.errorWords(refused("already_undone")))
    }

    @Test fun aCodeThisAppDoesNotKnowIsNeverShownAsACode() {
        assertEquals(R.string.topic_err_generic, TopicActions.errorWords(refused("brand_new_code")))
        assertEquals(R.string.topic_err_generic, TopicActions.errorWords(refused(null)))
        assertEquals(R.string.topic_err_generic, TopicActions.errorWords(null))
    }
}
