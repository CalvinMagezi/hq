package example.hq.spike.ui.chat

import example.hq.spike.calendar.CalendarRequest
import example.hq.spike.calendar.CalendarStore
import example.hq.spike.calendar.StoredEvent
import example.hq.spike.calendar.WritableCalendar
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

class DeviceCardsTest {
    private class Store(var allowed: Boolean = true, var calendars: List<WritableCalendar>) : CalendarStore {
        override fun hasPermission() = allowed
        override fun writableCalendars() = calendars
        override fun insert(calendarId: Long, request: CalendarRequest): Long? = null
        override fun read(eventId: Long): StoredEvent? = null
    }

    private val work = WritableCalendar(1, "Work", "a@example.com")
    private val home = WritableCalendar(2, "Home", "")
    private val words = CalendarWords("Calendar", "Save events to", "no access", "none", { "saving $it" })

    private fun card(store: Store, chosen: Long? = null): Pair<DeviceCards.Calendar, () -> Long?> {
        var now = chosen
        return DeviceCards.Calendar(store, { now }, { now = it }, words) to { now }
    }

    @Test fun onlyTheCalendarCardIsTheDevices() {
        assertTrue(DeviceCards.isDevice("calendar"))
        assertTrue(!DeviceCards.isDevice("model"))
    }

    @Test fun theCardListsTheCalendarsThatCanTakeEventsAndMarksTheChosenOne() {
        val (c, _) = card(Store(calendars = listOf(work, home)), chosen = 2)
        val row = c.read().rows.single()
        assertEquals("2", row.value)
        assertEquals(listOf("1", "2"), (row.control as CardControl.Choice).options.map { it.value })
        assertEquals("Work (a@example.com)", (row.control as CardControl.Choice).options[0].label)
    }

    @Test fun aChosenCalendarThatIsGoneShowsNoChoice() {
        val (c, _) = card(Store(calendars = listOf(work)), chosen = 9)
        assertNull(c.read().rows.single().value)
    }

    @Test fun noAccessOrNoCalendarIsAnoteNotAnEmptyCard() {
        assertEquals("no access", card(Store(allowed = false, calendars = listOf(work))).first.read().note)
        assertEquals("none", card(Store(calendars = emptyList())).first.read().note)
        assertTrue(card(Store(calendars = emptyList())).first.read().rows.isEmpty())
    }

    @Test fun aTapSavesTheChoiceAndUndoPutsTheOldOneBack() {
        val (c, now) = card(Store(calendars = listOf(work, home)), chosen = 1)
        val applied = c.apply("calendar", "2", "1")!!
        assertEquals(2L, now())
        assertEquals("saving Home", applied.summary)
        val undo = applied.undo!!
        assertEquals(CardUndo("calendar", "1", "2"), undo)
        c.apply(undo.key, undo.value, undo.expect)
        assertEquals(1L, now())
    }

    @Test fun withNoCalendarChosenYetThereIsNothingToUndo() {
        val (c, now) = card(Store(calendars = listOf(work, home)))
        assertNull(c.apply("calendar", "1", null)!!.undo)
        assertEquals(1L, now())
    }

    @Test fun aRowThatMovedOnRefusesTheChangeAndAnUnknownChoiceIsNotSaved() {
        val (c, now) = card(Store(calendars = listOf(work, home)), chosen = 2)
        try {
            c.apply("calendar", "1", "1")
            fail("a stale expect must be refused")
        } catch (e: CardConflict) {
            assertEquals(2L, now())
        }
        assertNull(c.apply("calendar", "7", null))
        assertNull(c.apply("other", "1", null))
        assertNotNull(c.apply("calendar", "2", "2"))
        assertEquals(2L, now())
    }
}
