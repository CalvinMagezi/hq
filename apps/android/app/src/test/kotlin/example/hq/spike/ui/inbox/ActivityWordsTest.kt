package example.hq.spike.ui.inbox

import example.hq.spike.testing.testWords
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

    // ---------------------------------------------------------------- since when

    @Test fun theOldestOfThemSaysSinceWhen() {
        val unread = listOf(update("new", false, "2026-10-22T09:00:00Z"), update("old", false, "2026-10-20T07:00:00Z"), update("mid", false, "2026-10-21T08:00:00Z"))
        // The oldest is two days before the newest, so it is named by day, not by time.
        val since = ActivityWords.since(w, unread)
        assertTrue(since, since!!.contains("Oct"))
    }

    @Test fun withNoTimeThereIsNoSince() {
        assertNull(ActivityWords.since(w, listOf(update("a", false, ""), update("b", false, "not a time"))))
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
