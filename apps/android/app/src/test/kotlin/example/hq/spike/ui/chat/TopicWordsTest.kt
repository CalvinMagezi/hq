package example.hq.spike.ui.chat

import java.time.Instant
import java.time.ZoneOffset
import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TopicWordsTest {
    private val now = Instant.parse("2026-12-05T10:00:00Z")
    private val utc = ZoneOffset.UTC
    private fun label(at: String) = TopicWords.dayLabel(at, now, utc, "Today", "Yesterday", Locale.ENGLISH)

    @Test fun todayYesterdayWeekdayThenDate() {
        assertEquals("Today", label("2026-12-05T01:00:00Z"))
        assertEquals("Yesterday", label("2026-12-04T23:00:00Z"))
        assertEquals("Wednesday", label("2026-12-02T09:00:00Z"))
        assertEquals("12 November", label("2026-11-12T09:00:00Z"))
    }

    @Test fun anUnreadableTimeSaysNothing() {
        assertEquals("", label("soon"))
        assertEquals("", TopicWords.longDate("", utc, Locale.ENGLISH))
    }

    @Test fun thePartOfADayOnlyForToday() {
        fun part(at: String) = TopicWords.dayPart(at, now, utc, "morning", "midday", "afternoon", "evening", Locale.ENGLISH)
        assertEquals("morning", part("2026-12-05T08:00:00Z"))
        assertEquals("midday", part("2026-12-05T13:00:00Z"))
        assertEquals("afternoon", part("2026-12-05T16:00:00Z"))
        assertEquals("evening", part("2026-12-05T20:00:00Z"))
        assertEquals("Thu", part("2026-12-03T20:00:00Z"))
    }

    @Test fun theScrolledBackLabelShowsOnlyForAnEarlierDay() {
        assertTrue(TopicWords.isEarlierDay("2026-12-04T23:59:00Z", now, utc))
        assertFalse(TopicWords.isEarlierDay("2026-12-05T00:01:00Z", now, utc))
        assertFalse(TopicWords.isEarlierDay("junk", now, utc))
    }

    @Test fun datesCarryNoYear() {
        assertEquals("19 November", TopicWords.longDate("2026-11-19T10:00:00Z", utc, Locale.ENGLISH))
        assertEquals("19 Nov", TopicWords.shortDate("2026-11-19T10:00:00Z", utc, Locale.ENGLISH))
    }
}
