package example.hq.spike.data

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AppLockTest {
    @Test fun aPinIsFourToEightAsciiDigits() {
        assertTrue(AppLock.validPin("2580"))
        assertTrue(AppLock.validPin("12345678"))
        assertFalse(AppLock.validPin("123"))
        assertFalse(AppLock.validPin("123456789"))
        assertFalse(AppLock.validPin("12a4"))
        assertFalse(AppLock.validPin("١٢٣٤"))
    }

    @Test fun theAppAsksAgainOnlyAfterTheMinutesAway() {
        val stopped = 1_000_000L
        assertFalse(AppLock.awayTooLong(null, stopped + 3_600_000, 5))
        assertFalse(AppLock.awayTooLong(stopped, stopped + 4 * 60_000, 5))
        assertTrue(AppLock.awayTooLong(stopped, stopped + 5 * 60_000, 5))
    }

    @Test fun hqsAnswerToAPinIsReadFromItsStatus() {
        assertEquals(AppLock.Outcome.Wrong(3, 0), AppLock.outcome(403, """{"tries_left":3,"wait_secs":0}"""))
        assertEquals(AppLock.Outcome.Wait(60), AppLock.outcome(429, """{"wait_secs":60}"""))
        assertEquals(AppLock.Outcome.Unreachable, AppLock.outcome(502, "not json"))
    }

    @Test fun aMissingFieldReadsAsOff() {
        assertEquals(AppLock.Status(false, 0, false, AppLock.DEFAULT_AWAY_MINUTES), AppLock.status(JSONObject("{}")))
        assertEquals(AppLock.Status(true, 30, false, 3), AppLock.status(JSONObject("""{"set":true,"wait_secs":30,"unlocked":false,"away_minutes":3}""")))
    }
}
