package example.hq.spike.ui.chat

import example.hq.spike.data.TopicItem
import example.hq.spike.data.TopicRef
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TopicAwayTest {
    private val left = Instant.parse("2026-12-05T08:00:00Z").toEpochMilli()
    private val now = Instant.parse("2026-12-05T09:04:00Z").toEpochMilli()
    private fun card(id: String, foldedAt: String, undo: Long? = null) =
        TopicItem.Card("card:$id", TopicRef(id, id, id.uppercase()), "f$id", 5, "a", "b", 1, null, false, false, foldedAt, foldedAt, undoEvent = undo)

    @Test fun countsTopicsFoldedAfterTheOwnerLeft() {
        val items = listOf(card("old", "2026-12-05T07:00:00Z", 1), card("a", "2026-12-05T08:30:00Z", 2), card("b", "2026-12-05T08:40:00Z", 3))
        val f = TopicAway.folds(items, left, now)!!
        assertEquals(2, f.topics)
        assertEquals(listOf(2L, 3L), f.undoEvents)
        assertTrue(f.undoable)
        assertEquals("card:b", f.afterItem)
        assertEquals(64, TopicAway.hoursAndMinutes(f.away).let { it.first * 60 + it.second })
    }

    @Test fun aShortAbsenceOrNothingFoldedSaysNothing() {
        val items = listOf(card("a", "2026-12-05T08:30:00Z", 2))
        assertNull(TopicAway.folds(items, left, left + 29 * 60_000L))
        assertNull(TopicAway.folds(items, null, now))
        assertNull(TopicAway.folds(listOf(card("old", "2026-12-05T07:00:00Z")), left, now))
    }

    @Test fun undoIsOfferedOnlyWhenEveryFoldCarriesAnEvent() {
        val f = TopicAway.folds(listOf(card("a", "2026-12-05T08:30:00Z", 2), card("b", "2026-12-05T08:40:00Z", null)), left, now)!!
        assertFalse(f.undoable)
        assertEquals(listOf(2L), f.undoEvents)
        assertFalse(TopicAway.folds(listOf(card("a", "2026-12-05T08:30:00Z", null)), left, now)!!.undoable)
    }

    @Test fun oneTopicFoldedTwiceCountsOnce() {
        val f = TopicAway.folds(listOf(card("a", "2026-12-05T08:30:00Z", 2), card("a", "2026-12-05T08:50:00Z", 5)), left, now)!!
        assertEquals(1, f.topics)
        assertEquals(listOf(5L), f.undoEvents)
    }

    @Test fun timeIsShownInMinutesAndNeverUnderOne() {
        assertEquals(0 to 1, TopicAway.hoursAndMinutes(10_000))
        assertEquals(1 to 4, TopicAway.hoursAndMinutes(64 * 60_000L))
        assertEquals(0 to 45, TopicAway.hoursAndMinutes(45 * 60_000L))
    }
}
