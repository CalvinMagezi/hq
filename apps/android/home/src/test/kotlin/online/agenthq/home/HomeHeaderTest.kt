package online.agenthq.home

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class HomeHeaderTest {
    private val now = 1_800_000_000_000L
    private val minute = 60_000L

    private fun event(title: String, fromNow: Long, minutes: Long = 30, allDay: Boolean = false) =
        HqCalendarEvent(now + fromNow * minute, now + (fromNow + minutes) * minute, allDay, title)

    @Test fun theEventUnderWayOrSoonestWithinThreeHours() {
        assertEquals("Stand-up", nextUp(listOf(event("Lunch", 90), event("Stand-up", -10)), now)?.title)
        assertEquals("Lunch", nextUp(listOf(event("Dinner", 170), event("Lunch", 90)), now)?.title)
    }

    @Test fun finishedDistantAllDayAndUntitledAreNotNext() {
        val events = listOf(
            event("Done", -60, minutes = 30),
            event("Tonight", 200),
            event("Holiday", 10, allDay = true),
            event("  ", 10),
        )
        assertNull(nextUp(events, now))
    }
}
