package example.hq.spike.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ReconnectPolicyTest {
    private fun waits(soon: Boolean) = generateSequence(ReconnectPolicy.MIN_WAIT_MS) { ReconnectPolicy.next(it, soon) }.take(6).toList()

    @Test fun waitsGrowToEightSecondsWhileHqStartsAndFifteenOtherwise() {
        assertEquals(listOf(1_000L, 2_000L, 4_000L, 8_000L, 8_000L, 8_000L), waits(soon = true))
        assertEquals(listOf(1_000L, 2_000L, 4_000L, 8_000L, 15_000L, 15_000L), waits(soon = false))
    }

    @Test fun theDelayIsSpreadByAFifthAndNeverPastTheCapInForce() {
        assertEquals(800L, ReconnectPolicy.delayFor(1_000, soon = false, roll = 0.0))
        assertEquals(1_000L, ReconnectPolicy.delayFor(1_000, soon = false, roll = 0.5))
        // A long wait that was already running is cut down once HQ is starting again.
        assertEquals(8_000L, ReconnectPolicy.delayFor(15_000, soon = true, roll = 0.5))
    }

    @Test fun onlyTheRestartFrameStartsARestartWindow() {
        assertEquals(31_000L, RestartNotice.until("""{"type":"system:restarting","expected_secs":20}""", 1_000))
        assertEquals(30_000L, RestartNotice.until("""{"type":"system:restarting"}""", 0))
        assertNull(RestartNotice.until("""{"type":"text","content":"\"system:restarting\""}""", 0))
        assertNull(RestartNotice.until("""{"type":"inbox:change"}""", 0))
        assertNull(RestartNotice.until("\"system:restarting\"", 0))
    }
}
