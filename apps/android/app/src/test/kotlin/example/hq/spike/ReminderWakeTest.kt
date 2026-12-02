package example.hq.spike

import example.hq.spike.ReminderWake.Due
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ReminderWakeTest {
    private val now = 1_800_000_000_000L
    private fun due(secondsFromNow: Long, title: String = "Call Moses", source: String = ReminderWake.SOURCE_SERVER) =
        Due(now / 1000 + secondsFromNow, title, source)

    @Test fun theListIsReadFromWhatHqSends() {
        val body = """{"time_zone":"Africa/Kampala","now":1,"reminders":[
            {"id":"a","title":"Call Moses","status":"active","due_epoch":1800000600},
            {"id":"b","title":"No time","status":"active"},
            {"id":"","title":"No id","status":"active","due_epoch":1800000700},
            {"id":"c","title":"Done one","status":"done","due_epoch":1800000800}]}"""
        assertEquals(listOf(Due(1_800_000_600L, "Call Moses", ReminderWake.SOURCE_LOCAL)), ReminderWake.parse(body, ReminderWake.SOURCE_LOCAL))
        assertEquals(emptyList<Due>(), ReminderWake.parse("not json", ReminderWake.SOURCE_LOCAL))
        assertEquals(emptyList<Due>(), ReminderWake.parse("{}", ReminderWake.SOURCE_LOCAL))
    }

    @Test fun theAlarmIsSetForTheSoonestRingStillAhead() {
        val dues = listOf(due(7200), due(600), due(-3600))
        assertEquals(now + 600_000 + ReminderWake.LATE_MS, ReminderWake.nextWake(dues, now))
        assertNull(ReminderWake.nextWake(emptyList(), now))
        assertNull(ReminderWake.nextWake(listOf(due(-3600)), now))
    }

    @Test fun aRingThatIsTenSecondsAwayStillCountsAsAhead() {
        assertEquals(now + 10_000 + ReminderWake.LATE_MS, ReminderWake.nextWake(listOf(due(10)), now))
        assertNull(ReminderWake.nextWake(listOf(due(-60)), now))
    }

    @Test fun theAlarmCoversTheReminderThatWasDueAndNotOldNews() {
        val atAlarm = now + ReminderWake.LATE_MS
        val rung = due(0)
        val later = due(3600)
        val old = due(-3600)
        assertEquals(listOf(rung), ReminderWake.justRung(listOf(rung, later, old), atAlarm))
    }

    @Test fun aReminderWhoseHqDidNotAnswerIsTheOneTheWakeSaysItself() {
        val local = due(0, source = ReminderWake.SOURCE_LOCAL)
        val server = due(0, source = ReminderWake.SOURCE_SERVER)
        assertTrue(ReminderWake.answeredBy(local, Alerts.LOCAL_OK))
        assertFalse(ReminderWake.answeredBy(server, Alerts.LOCAL_OK))
        assertTrue(ReminderWake.answeredBy(server, Alerts.LOCAL_OK or Alerts.SERVER_OK))
        assertFalse(ReminderWake.answeredBy(local, 0))
    }
}
