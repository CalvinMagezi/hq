package example.hq.spike.ui.inbox

import example.hq.spike.testing.testWords
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** What Activity counts as unread, what the "While you were away" card says, and how Done is split. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ActivityWordsTest {
    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private val w = testWords()

    private fun update(id: String, read: Boolean?, at: String = "2026-10-21T08:00:00Z") =
        InboxCard(id, CardKind.Update, "Update $id", "", "", at, CardIcon.Info, null, false, "", null, "", "info", read = read)

    // ---------------------------------------------------------------- unread

    @Test fun onlyTheUnreadUpdatesCount() {
        val list = listOf(update("a", false), update("b", true), update("c", false))
        assertEquals(listOf("a", "c"), ActivityWords.unread(list).map { it.id })
    }

    @Test fun anHqThatDoesNotSendTheFlagLeavesEveryUpdateUnread() {
        val list = listOf(update("a", null), update("b", null))
        assertEquals(2, ActivityWords.unread(list).size)
    }

    @Test fun oneKnownFlagMakesTheRestWhatItSays() {
        // Once HQ says anything about reading, a row with no flag is not counted: HQ would have said.
        val list = listOf(update("a", null), update("b", true), update("c", false))
        assertEquals(listOf("c"), ActivityWords.unread(list).map { it.id })
    }

    @Test fun nothingUnreadIsAnEmptyList() {
        assertTrue(ActivityWords.unread(emptyList()).isEmpty())
        assertTrue(ActivityWords.unread(listOf(update("a", true))).isEmpty())
    }

    // ---------------------------------------------------------------- the card

    @Test fun theCardShowsThreeRowsAndCountsTheRest() {
        val unread = (1..5).map { update("u$it", false) }
        val away = ActivityWords.awayRows(unread)
        assertEquals(listOf("u1", "u2", "u3"), away.rows.map { it.id })
        assertEquals(2, away.more)
    }

    @Test fun fewerThanThreeShowAllOfThemAndNoMore() {
        val away = ActivityWords.awayRows(listOf(update("a", false), update("b", false)))
        assertEquals(2, away.rows.size)
        assertEquals(0, away.more)
        assertEquals(0, ActivityWords.awayRows(emptyList()).more)
    }

    @Test fun exactlyThreeHasNoMore() {
        assertEquals(0, ActivityWords.awayRows((1..3).map { update("u$it", false) }).more)
    }

    @Test fun theLineNamesTheCountAndWhenTheOldestArrived() {
        val unread = listOf(update("new", false, "2026-10-22T09:00:00Z"), update("old", false, "2026-10-20T07:00:00Z"), update("mid", false, "2026-10-21T08:00:00Z"))
        val line = ActivityWords.awayLine(w, unread)
        assertTrue(line, line.startsWith("3 updates since "))
        // The oldest is two days before the newest, so it is named by day, not by time.
        assertTrue(line, line.contains("Oct"))
    }

    @Test fun oneUpdateIsSingular() {
        assertTrue(ActivityWords.awayLine(w, listOf(update("a", false, "2026-10-21T08:00:00Z"))).startsWith("1 update since "))
    }

    @Test fun anUpdateTodayIsNamedByTheTimeOfDay() {
        val now = Instant.now().minusSeconds(60).toString()
        val line = ActivityWords.awayLine(w, listOf(update("a", false, now)))
        assertTrue(line, line.startsWith("1 update since "))
        assertTrue(line, Regex("\\d{1,2}:\\d{2}").containsMatchIn(line))
    }

    @Test fun withNoTimeTheLineIsOnlyTheCount() {
        val unread = listOf(update("a", false, ""), update("b", false, "not a time"))
        assertNull(ActivityWords.since(w, unread))
        assertEquals("2 updates", ActivityWords.awayLine(w, unread))
    }

    // ---------------------------------------------------------------- done

    private fun entry(id: String, expired: Boolean) = DoneEntry(id, "Entry $id", "2026-10-21T08:00:00Z", expired)

    @Test fun doneSplitsWhatWasDecidedFromWhatHqStoppedWaitingOn() {
        val done = listOf(entry("a", false), entry("b", true), entry("c", false), entry("d", true))
        assertEquals(listOf("a", "c"), ActivityWords.decided(done).map { it.id })
        assertEquals(listOf("b", "d"), ActivityWords.gone(done).map { it.id })
    }

    @Test fun anEmptyDoneHasNothingToClear() {
        assertFalse(ActivityWords.canClear(emptyList()))
        assertTrue(ActivityWords.canClear(listOf(entry("a", true))))
        assertTrue(ActivityWords.canClear(listOf(entry("a", false))))
    }
}
