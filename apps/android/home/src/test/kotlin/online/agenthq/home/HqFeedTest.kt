package online.agenthq.home

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class HqFeedTest {
    @get:Rule val folder = TemporaryFolder()

    private val now = 1_800_000_000_000L
    private val live = HqState(1, emptyList(), now)

    @Test fun aShortWaitIsNotMentionedAndALongOneIs() {
        val held = hqFeed(true, null, live, now)
        assertTrue(held.settled(0).quiet)
        assertTrue(held.settled(GRACE_MS - 1).quiet)
        assertEquals(held, held.settled(GRACE_MS))
        val fresh = hqFeed(true, live, null, now)
        assertEquals(fresh, fresh.settled(0))
    }

    @Test fun showsNothingWithoutHq() {
        assertEquals(HqFeed(), hqFeed(false, live, live, now))
    }

    @Test fun showsAFreshAnswer() {
        assertEquals(HqFeed(HqPhase.Live, live), hqFeed(true, live, null, now))
    }

    @Test fun holdsTheLastAnswerWhileHqCannotBeRead() {
        assertEquals(HqFeed(HqPhase.Reconnecting, live), hqFeed(true, null, live, now))
        val down = HqState(0, emptyList(), now, offline = true)
        assertEquals(HqFeed(HqPhase.Reconnecting, live), hqFeed(true, down, live, now))
        val old = live.copy(updatedAt = now - TEN_MINUTES_MS - 1)
        assertEquals(HqFeed(HqPhase.Reconnecting, old, ageMinutes = 10), hqFeed(true, old, old, now))
    }

    @Test fun isConnectingWhenThereIsNothingToHold() {
        assertEquals(HqFeed(HqPhase.Connecting), hqFeed(true, null, null, now))
        assertEquals(HqFeed(HqPhase.Connecting), hqFeed(true, HqState(0, emptyList(), now, offline = true), null, now))
        val ancient = live.copy(updatedAt = now - HELD_MAX_MS - 1)
        assertEquals(HqFeed(HqPhase.Connecting), hqFeed(true, null, ancient, now))
    }

    @Test fun takesFactsFromAnOfflineAnswerWhenNothingIsRemembered() {
        val down = HqState(2, emptyList(), now, offline = true)
        assertEquals(HqFeed(HqPhase.Reconnecting, down), hqFeed(true, down, null, now))
    }

    @Test fun cacheRoundTripsAndClears() {
        val cache = HqStateCache(folder.root)
        assertTrue(cache.save("""{"v":1,"updatedAt":$now,"approvals":1,"agents":[]}"""))
        assertEquals(live, HqStateCache(folder.root).load())
        cache.clear()
        assertEquals(null, cache.load())
    }

    @Test fun heldFactsOfferNoAnswerButtonsAndDropFinishedEvents() {
        val state = HqState(
            2,
            emptyList(),
            now - TEN_MINUTES_MS - 1,
            approvalItems = listOf(HqApproval("a", "builder", "run it", "allow")),
            approvalErrorAt = 5,
            calendarEvents = listOf(
                HqCalendarEvent(now - 2_000, now - 1_000, false, "Over"),
                HqCalendarEvent(now + 1_000, now + 2_000, false, "Next"),
            ),
            askItems = listOf(HqAsk("q", "Which?", "one", listOf(HqAskChoice("x", "Yes")))),
        )
        val rows = todayWidgetRows(state, false, now, TodayWidgetVisibility(), held = true)!!
        assertEquals("open", rows.approvals.single().reach)
        assertTrue(rows.asks.single().choices.isEmpty())
        assertEquals(false, rows.approvalFailed)
        assertEquals(listOf("Next"), rows.calendar.map { it.title })
        assertEquals(listOf("Next"), todayWidgetRows(state.copy(updatedAt = now), false, now, TodayWidgetVisibility())!!.calendar.map { it.title })
    }
}
