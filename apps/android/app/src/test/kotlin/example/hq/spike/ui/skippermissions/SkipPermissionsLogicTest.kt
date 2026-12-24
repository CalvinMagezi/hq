package example.hq.spike.ui.skippermissions

import java.time.Instant
import java.time.ZoneId
import org.junit.Assert.assertEquals
import org.junit.Test

class SkipPermissionsLogicTest {
    private val kampala = ZoneId.of("Africa/Kampala")

    @Test fun untilSevenAtNightIsTheNextMorning() {
        // 22:00 in Kampala is 19:00 UTC; 7 AM is nine hours on.
        assertEquals(9 * 60, SkipPermissionsLogic.minutesUntil(7, Instant.parse("2026-12-20T19:00:00Z"), kampala))
    }

    @Test fun untilSevenJustBeforeSevenMeansTomorrow() {
        assertEquals(24 * 60 + 2, SkipPermissionsLogic.minutesUntil(7, Instant.parse("2026-12-20T03:58:00Z"), kampala))
    }

    @Test fun untilSevenEarlyMorningStaysToday() {
        assertEquals(2 * 60, SkipPermissionsLogic.minutesUntil(7, Instant.parse("2026-12-20T02:00:00Z"), kampala))
    }

    @Test fun aLostConnectionKeepsItOnUntilItsOwnTimerAndForeverWithoutOne() {
        val timed = SkipPermissionsStatus(active = true, endsAtSecs = 10_000)
        assertEquals(timed, SkipPermissionsLogic.unheard(timed, nowSecs = 9_999))
        assertEquals(timed.copy(active = false, endsAtSecs = null), SkipPermissionsLogic.unheard(timed, nowSecs = 10_000))
        val open = SkipPermissionsStatus(active = true)
        assertEquals(open, SkipPermissionsLogic.unheard(open, nowSecs = Long.MAX_VALUE))
    }
}
