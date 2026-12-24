package example.hq.spike.data

import example.hq.spike.update.AppVisibility
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PresenceRulesTest {
    private val main = AppVisibility.MAIN_CHAT

    @Test fun a_change_goes_out_at_once() {
        assertTrue(PresenceRules.shouldSend(chat = main, last = null, sentAt = 0, now = 1))
        assertTrue(PresenceRules.shouldSend(chat = null, last = main, sentAt = 0, now = 1))
        assertTrue("from the main chat into a topic", PresenceRules.shouldSend(chat = "th-1", last = main, sentAt = 0, now = 1))
    }

    @Test fun a_phone_that_keeps_looking_repeats_it_before_hq_forgets() {
        assertFalse(PresenceRules.shouldSend(chat = main, last = main, sentAt = 0, now = ChatConnection.HEARTBEAT_MS - 1))
        assertTrue(PresenceRules.shouldSend(chat = main, last = main, sentAt = 0, now = ChatConnection.HEARTBEAT_MS))
        assertEquals(ChatConnection.HEARTBEAT_MS - 5, PresenceRules.restMs(chat = main, last = main, sentAt = 0, now = 5))
    }

    @Test fun a_phone_that_is_not_looking_says_nothing_more_and_sleeps_until_the_owner_moves() {
        assertFalse(PresenceRules.shouldSend(chat = null, last = null, sentAt = 0, now = 10 * ChatConnection.HEARTBEAT_MS))
        assertNull(PresenceRules.restMs(chat = null, last = null, sentAt = 0, now = 10 * ChatConnection.HEARTBEAT_MS))
    }

    @Test fun a_frame_that_could_not_be_sent_is_tried_again_soon() {
        assertEquals(ChatConnection.PRESENCE_RETRY_MS, PresenceRules.restMs(chat = null, last = main, sentAt = 0, now = 1))
        assertEquals(ChatConnection.PRESENCE_RETRY_MS, PresenceRules.restMs(chat = "th-1", last = main, sentAt = 0, now = 1))
    }
}
