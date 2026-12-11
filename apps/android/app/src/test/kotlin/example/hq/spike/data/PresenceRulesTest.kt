package example.hq.spike.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PresenceRulesTest {
    @Test fun a_change_goes_out_at_once() {
        assertTrue(PresenceRules.shouldSend(looking = true, last = false, sentAt = 0, now = 1))
        assertTrue(PresenceRules.shouldSend(looking = false, last = true, sentAt = 0, now = 1))
    }

    @Test fun a_phone_that_keeps_looking_repeats_it_before_hq_forgets() {
        assertFalse(PresenceRules.shouldSend(looking = true, last = true, sentAt = 0, now = ChatConnection.HEARTBEAT_MS - 1))
        assertTrue(PresenceRules.shouldSend(looking = true, last = true, sentAt = 0, now = ChatConnection.HEARTBEAT_MS))
    }

    @Test fun a_phone_that_is_not_looking_says_nothing_more() {
        assertFalse(PresenceRules.shouldSend(looking = false, last = false, sentAt = 0, now = 10 * ChatConnection.HEARTBEAT_MS))
    }

    @Test fun the_loop_sleeps_only_when_the_screen_is_away_and_hq_was_told() {
        assertTrue(PresenceRules.restsWhileAway(visible = false, last = false))
        // Still looking as far as HQ knows: the loop must run once more to retract it.
        assertFalse(PresenceRules.restsWhileAway(visible = false, last = true))
        // On screen in another page, the chat may open at any moment and that is not a flow, so the loop keeps looking.
        assertFalse(PresenceRules.restsWhileAway(visible = true, last = false))
        assertEquals(false, PresenceRules.restsWhileAway(visible = true, last = true))
    }
}
