package example.hq.spike.ui.search

import example.hq.spike.data.TopicRef
import example.hq.spike.testing.testWords
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class TagSearchTest {
    private val w = testWords()
    private val topic = TagTopic(TopicRef("tp1", "portfolio-launch", "Portfolio launch"), notes = 12, messages = 48)

    @Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    @Test fun aTagAloneIsATagAndTheOtherWordsAreTheRest() {
        assertEquals(TagQuery("portfolio-launch", ""), SearchMatch.tagQuery("#portfolio-launch"))
        assertEquals(TagQuery("launch", "budget plan"), SearchMatch.tagQuery("budget #launch plan"))
        assertEquals(TagQuery("launch", ""), SearchMatch.tagQuery("  #launch  "))
    }

    @Test fun onlyTheFirstTagCountsAndTheSecondStaysInTheWords() {
        assertEquals(TagQuery("one", "#two"), SearchMatch.tagQuery("#one #two"))
    }

    @Test fun noTagWhenTheHashIsLoneShortOrInsideAWord() {
        assertNull(SearchMatch.tagQuery("#"))
        assertNull(SearchMatch.tagQuery("#a"))
        assertNull(SearchMatch.tagQuery("issue#12"))
        assertNull(SearchMatch.tagQuery("plain words"))
        assertNull(SearchMatch.tagQuery(""))
    }

    @Test fun theCountsLineSaysNotesThenMessages() {
        assertEquals("12 notes · 48 messages", SearchWords.tagCounts(w, topic))
        assertEquals("1 note · 1 message", SearchWords.tagCounts(w, topic.copy(notes = 1, messages = 1)))
    }

    @Test fun aTopicWithNoNoteHitsIsStillSomethingFound() {
        val ui = SearchUi(query = "#portfolio-launch", scope = SearchScope.Notes, tagTopic = topic)
        assertFalse(SearchWords.noMatch(ui))
        assertFalse(SearchWords.noMatch(ui.copy(scope = SearchScope.All)))
        assertTrue(SearchWords.noMatch(ui.copy(tagTopic = null)))
    }
}
