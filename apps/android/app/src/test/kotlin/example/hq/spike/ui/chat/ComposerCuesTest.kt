package example.hq.spike.ui.chat

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ComposerCuesTest {
    @Test fun anAskForTheCursorIsAnsweredOnceNotEachTimeTheBoxComesBack() {
        assertTrue(ComposerCues.focusDue(asked = 1, served = 0))
        // The box answered; coming back to the chat tab later leaves the keyboard alone.
        assertFalse(ComposerCues.focusDue(asked = 1, served = 1))
        assertTrue(ComposerCues.focusDue(asked = 2, served = 1))
        assertFalse(ComposerCues.focusDue(asked = 0, served = 0))
    }

    @Test fun anAskThatCameWhileTheBoxWasAwayStillOpensTheKeyboardWhenItReturns() {
        // A link with compose=1 can arrive before the chat is drawn: nothing served yet, so the box takes the cursor on arrival.
        assertTrue(ComposerCues.focusDue(asked = 3, served = 2))
    }

    @Test fun theKeyboardClosesOnlyForASendMadeWhileTheBoxIsUp() {
        assertFalse(ComposerCues.sentSince(whenShown = 4, now = 4))
        assertTrue(ComposerCues.sentSince(whenShown = 4, now = 5))
        assertFalse(ComposerCues.sentSince(whenShown = 0, now = 0))
    }
}
