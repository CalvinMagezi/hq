package example.hq.spike.ui.walkaway

import java.time.Instant
import java.time.ZoneId
import org.junit.Assert.assertEquals
import org.junit.Test

class WalkAwayLogicTest {
    private val kampala = ZoneId.of("Africa/Kampala")

    @Test fun untilSevenAtNightIsTheNextMorning() {
        // 22:00 in Kampala is 19:00 UTC; 7 AM is nine hours on.
        assertEquals(9 * 60, WalkAwayLogic.minutesUntil(7, Instant.parse("2026-12-20T19:00:00Z"), kampala))
    }

    @Test fun untilSevenJustBeforeSevenMeansTomorrow() {
        // 06:58 local is under five minutes from 7:00, so the request is for the next day.
        assertEquals(24 * 60 + 2, WalkAwayLogic.minutesUntil(7, Instant.parse("2026-12-20T03:58:00Z"), kampala))
    }

    @Test fun untilSevenEarlyMorningStaysToday() {
        assertEquals(2 * 60, WalkAwayLogic.minutesUntil(7, Instant.parse("2026-12-20T02:00:00Z"), kampala))
    }

    @Test fun requestsStayInsideTheServersLimits() {
        assertEquals(5, WalkAwayLogic.clamp(1))
        assertEquals(180, WalkAwayLogic.clamp(180))
        assertEquals(1440, WalkAwayLogic.clamp(5000))
        assertEquals(600, WalkAwayLogic.clamp(5000, max = 600))
    }

    @Test fun timeLeftSplitsIntoHoursAndMinutes() {
        assertEquals(2 to 10, WalkAwayLogic.hoursAndMinutes(130))
        assertEquals(0 to 0, WalkAwayLogic.hoursAndMinutes(-3))
    }

    @Test fun aLostConnectionKeepsWalkAwayOnlyUntilItsOwnEnd() {
        val on = WalkAwayStatus(active = true, endsAtSecs = 10_000, minutesLeft = 60)
        assertEquals(on.copy(minutesLeft = 2), WalkAwayLogic.unheard(on, nowSecs = 9_881))
        assertEquals(on.copy(active = false, minutesLeft = 0), WalkAwayLogic.unheard(on, nowSecs = 10_000))
        assertEquals(WalkAwayStatus(), WalkAwayLogic.unheard(WalkAwayStatus(), nowSecs = 10_000))
    }
}
