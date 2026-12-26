package example.hq.spike.screen

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HandsOnTest {
    private var at = 1_000_000L
    private val hands = HandsOn { at }

    @Test fun stopKeepsHqOffForAMinuteThenLetsItAsk() {
        assertFalse(hands.stopped())
        hands.stop()
        assertTrue(hands.stopped())
        at += HandsOn.HOLD_OFF_MS - 1
        assertTrue(hands.stopped())
        at += 1
        assertFalse(hands.stopped())
    }

    @Test fun aTouchWhileHqWorksIsNotAStop() {
        hands.hqStep()
        hands.touch()
        assertTrue(hands.taken())
        assertFalse(hands.stopped())
    }
}
