package online.agenthq.home

import java.time.LocalDate
import java.time.LocalDateTime
import java.time.ZoneId
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class CalendarDayTest {
    private val zone = ZoneId.of("Africa/Kampala")
    private val now = at(2026, 3, 10, 9, 0)

    private fun at(year: Int, month: Int, day: Int, hour: Int, minute: Int) =
        LocalDateTime.of(year, month, day, hour, minute).atZone(zone).toInstant().toEpochMilli()

    /** How the calendar stores an all-day event: midnight UTC of its date. */
    private fun allDay(day: Int) = LocalDate.of(2026, 3, day).atStartOfDay(ZoneOffset.UTC).toInstant().toEpochMilli()

    private fun timed(day: Int) = calendarDay(at(2026, 3, day, 14, 0), false, now, zone)

    private fun whole(day: Int) = calendarDay(allDay(day), true, now, zone)

    @Test fun onlyTodaysEventIsSaidByItsTimeAlone() {
        assertEquals(CalendarDay.Today, timed(10))
        assertEquals(CalendarDay.Tomorrow, timed(11))
        assertEquals(CalendarDay.ThisWeek, timed(12))
        assertEquals(CalendarDay.ThisWeek, timed(16))
        assertEquals(CalendarDay.Later, timed(17))
        assertEquals(CalendarDay.Running, timed(9))
    }

    @Test fun anAllDayEventOnALaterDaySaysWhichDay() {
        assertEquals(CalendarDay.AllDayToday, whole(10))
        assertEquals(CalendarDay.AllDayToday, whole(8))
        assertEquals(CalendarDay.AllDayTomorrow, whole(11))
        assertEquals(CalendarDay.AllDayThisWeek, whole(14))
        assertEquals(CalendarDay.Later, whole(24))
    }

    @Test fun anAllDayEventKeepsItsDateWestOfGreenwich() {
        val away = ZoneId.of("America/New_York")
        val morning = LocalDateTime.of(2026, 3, 10, 9, 0).atZone(away).toInstant().toEpochMilli()
        assertEquals(CalendarDay.AllDayToday, calendarDay(allDay(10), true, morning, away))
        assertEquals(CalendarDay.AllDayTomorrow, calendarDay(allDay(11), true, morning, away))
    }

    @Test fun yesterdaysAllDayEventIsOverAtMidnightHereNotThreeHoursLater() {
        val yesterday = HqCalendarEvent(allDay(9), allDay(10), true, "Holiday")
        val justAfterMidnight = at(2026, 3, 10, 0, 30)
        assertTrue(yesterday.over(justAfterMidnight, zone))
        assertFalse(HqCalendarEvent(allDay(10), allDay(11), true, "Holiday").over(justAfterMidnight, zone))
    }
}
