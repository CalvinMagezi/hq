package example.hq.spike.data

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Which frames on hq's chat socket ring the alert loop, so it can wait two minutes between looks. */
class ChangeFramesTest {
    @Test fun aPlaceChangingRingsIt() {
        for (place in listOf("inbox", "notes", "helpers", "budget", "settings")) {
            assertTrue(place, ChangeFrames.wakesAlerts("""{"type":"$place:change"}"""))
        }
    }

    @Test fun theNotificationCountsMovingRingsIt() {
        assertTrue(ChangeFrames.wakesAlerts("""{"type":"notification:badge_count","unread_count":2,"pending_approvals_count":1}"""))
    }

    @Test fun aReplyEndingRingsIt() {
        assertTrue(ChangeFrames.wakesAlerts("""{"type":"turn_end","thread_id":"t-1","message_id":"m-1","stopped":false}"""))
    }

    @Test fun aStreamedWordDoesNot() {
        assertFalse(ChangeFrames.wakesAlerts("""{"type":"text_delta","thread_id":"t-1","content":"hello"}"""))
    }

    /** A long frame (a reply's text) is not read at all, so streaming a long answer costs nothing here. */
    @Test fun aLongFrameIsNotLookedInto() {
        assertFalse(ChangeFrames.wakesAlerts("""{"type":"text_delta","content":"${"x".repeat(700)}:change\""}"""))
    }

    @Test fun onlyWhatWaitsOnTheOwnerMovesTheInbox() {
        assertTrue(ChangeFrames.movesInbox("""{"type":"inbox:change"}"""))
        assertTrue(ChangeFrames.movesInbox("""{"type":"notification:badge_count","unread_count":2}"""))
        assertTrue(ChangeFrames.movesInbox("""{"action":"approve","id":"v-1","new_state":"approved","type":"notification:resolved"}"""))
        assertFalse(ChangeFrames.movesInbox("""{"type":"helpers:change"}"""))
        assertFalse(ChangeFrames.movesInbox("""{"type":"turn_end","thread_id":"t-1"}"""))
    }
}
