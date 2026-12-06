package example.hq.spike.voice

import java.time.LocalDateTime
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class LocalVerbsTest {
    /** A Tuesday, 14:10. */
    private val now = LocalDateTime.of(2026, 12, 8, 14, 10, 30)

    private fun parse(s: String) = LocalVerbs.parse(s, now)

    @Test fun aNoteNeedsAnExplicitOpener() {
        assertEquals(LocalVerb.Note("Buy milk"), parse("Make a note buy milk"))
        assertEquals(LocalVerb.Note("Buy milk"), parse("note: buy milk."))
        assertEquals(LocalVerb.Note("The meeting moved to Friday"), parse("Note that the meeting moved to Friday"))
        assertEquals(LocalVerb.Note("Call the bank"), parse("note to self, call the bank"))
        assertEquals(LocalVerb.Note("Pay rent"), parse("please save a note of pay rent"))
        assertNull(parse("notebook prices in Kampala"))
        assertNull(parse("what notes do I have"))
        assertNull(parse("make a note"))
    }

    @Test fun aTaskNeedsAnExplicitOpenerToo() {
        assertEquals(LocalVerb.Task("Send the invoice"), parse("Add a task to send the invoice"))
        assertEquals(LocalVerb.Task("Send the invoice"), parse("task: send the invoice"))
        assertEquals(LocalVerb.Task("Renew the licence"), parse("create a new to-do renew the licence"))
        assertNull(parse("task list please"))
        assertNull(parse("tasks due today"))
    }

    @Test fun aReminderInMinutesOrHoursIsCountedFromNow() {
        assertEquals(LocalVerb.Remind("Call Sam", LocalDateTime.of(2026, 12, 8, 14, 30)), parse("Remind me in 20 minutes to call Sam"))
        assertEquals(LocalVerb.Remind("Call Sam", LocalDateTime.of(2026, 12, 8, 16, 10)), parse("remind me to call Sam in two hours"))
        assertEquals(LocalVerb.Remind("Take the tablet", LocalDateTime.of(2026, 12, 8, 14, 40)), parse("remind me in half an hour to take the tablet"))
        assertEquals(LocalVerb.Remind("Renew the visa", LocalDateTime.of(2026, 12, 11, 14, 10)), parse("remind me in 3 days to renew the visa"))
    }

    @Test fun aClockTimeWithAmOrPmIsTakenAsSaid() {
        assertEquals(LocalVerb.Remind("Call Sam", LocalDateTime.of(2026, 12, 8, 17, 0)), parse("remind me at 5 pm to call Sam"))
        assertEquals(LocalVerb.Remind("Call Sam", LocalDateTime.of(2026, 12, 9, 9, 30)), parse("remind me tomorrow at 9:30 am to call Sam"))
        assertEquals(LocalVerb.Remind("Call Sam", LocalDateTime.of(2026, 12, 9, 9, 0)), parse("remind me to call Sam at 9 a.m. tomorrow"))
    }

    @Test fun aBareHourIsTheNextTimeThatHourComes() {
        assertEquals(LocalVerb.Remind("Call Sam", LocalDateTime.of(2026, 12, 8, 17, 0)), parse("remind me at 5 to call Sam"))
        // 14:10 now: 9 comes next at 21:00 tonight, not at 09:00 tomorrow.
        assertEquals(LocalVerb.Remind("Lock up", LocalDateTime.of(2026, 12, 8, 21, 0)), parse("remind me at 9 to lock up"))
        assertEquals(LocalVerb.Remind("Lock up", LocalDateTime.of(2026, 12, 8, 21, 0)), parse("remind me tonight at 9 to lock up"))
        assertEquals(LocalVerb.Remind("Board", LocalDateTime.of(2026, 12, 8, 18, 45)), parse("remind me at 18:45 to board"))
    }

    @Test fun anHourThatHasPassedTodayRollsToTomorrowOnlyWhenNoDayWasNamed() {
        assertEquals(LocalVerb.Remind("Stretch", LocalDateTime.of(2026, 12, 9, 13, 0)), parse("remind me at 1 pm to stretch"))
        assertNull(parse("remind me today at 1 pm to stretch"))
    }

    @Test fun whatCannotBeReadForCertainIsLeftToHq() {
        assertNull(parse("remind me to call Sam"))
        assertNull(parse("remind me tomorrow to call Sam"))
        assertNull(parse("remind me in 5 minutes at 6 pm to call Sam"))
        assertNull(parse("remind me at 25 to call Sam"))
        assertNull(parse("remind me at 9:75 am to call Sam"))
        assertNull(parse("remind me at 5 pm"))
        assertNull(parse("what is due today"))
        assertNull(parse(""))
    }
}
