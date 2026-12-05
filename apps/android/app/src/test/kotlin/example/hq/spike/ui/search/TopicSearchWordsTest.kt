package example.hq.spike.ui.search

import example.hq.spike.data.MessageHit
import example.hq.spike.data.SnippetPart
import example.hq.spike.data.TopicHit
import example.hq.spike.data.TopicRef
import example.hq.spike.testing.testWords
import example.hq.spike.ui.chat.TopicWords
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.time.Instant

@RunWith(RobolectricTestRunner::class)
class TopicSearchWordsTest {
    private val w = testWords()
    private val now = Instant.parse("2026-12-05T12:00:00Z")
    private val launch = TopicRef("tp1", "portfolio-launch", "Portfolio launch")

    @Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private fun topic(ref: TopicRef = launch, settled: Boolean = true, count: Int = 52) =
        TopicHit(ref, settled, count, 4, "2026-11-18T09:00:00Z", "2026-11-19T10:00:00Z".takeIf { settled })

    @Test fun theFieldSaysItSearchesTopicsOnlyWhileTopicsAreOnAndOnlyInChats() {
        assertEquals("Search this chat and its topics", SearchWords.field(w, SearchScope.Chats, topics = true))
        assertEquals("Search what was said", SearchWords.field(w, SearchScope.Chats, topics = false))
        assertEquals(SearchWords.field(w, SearchScope.All), SearchWords.field(w, SearchScope.All, topics = true))
    }

    @Test fun aSettledTopicSaysWhenItSettledAndAnOpenOneWhenItWasLastActive() {
        assertEquals("Settled 19 Nov · 52 messages", SearchWords.topicLine(w, topic()))
        assertEquals("Active 18 Nov · 1 message", SearchWords.topicLine(w, topic(settled = false, count = 1)))
    }

    @Test fun aMessageInATopicShowsItsTagAndALooseOneShowsTheUsualLine() {
        val snippet = listOf(SnippetPart("merge", true))
        val filed = MessageHit("m1", "main", "", true, "user", "2026-12-05T08:00:00Z", "android", false, snippet, topic = launch)
        assertTrue(SearchWords.topicMessageLine(w, filed, now).startsWith("#portfolio-launch · "))
        val loose = filed.copy(topic = null)
        assertEquals(SearchWords.messageLine(w, loose, now), SearchWords.topicMessageLine(w, loose, now))
    }

    @Test fun theTagChipsPutTheActiveOneFirstAndNameEachTopicOnce() {
        val other = TopicRef("tp2", "taxes", "Taxes")
        val ui = SearchUi(topics = listOf(topic(), topic(other), topic(launch.copy(id = "tp3"))), topicTag = "taxes")
        assertEquals(listOf("taxes", "portfolio-launch"), SearchWords.topicChips(ui))
        assertEquals(emptyList<String>(), SearchWords.topicChips(SearchUi()))
    }

    @Test fun topicsCountInTheChatsChipAndAreNotNothing() {
        val ui = SearchUi(query = "merge", topics = listOf(topic()))
        assertEquals(1, SearchWords.countOf(ui, SearchScope.Chats))
        assertEquals(false, SearchWords.noMatch(ui))
    }

    @Test fun theTimesHqUsesAreSaidInTheLargestWholeUnit() {
        assertEquals("30 minutes", TopicWords.foldAfter(w, 30))
        assertEquals("1 hour", TopicWords.foldAfter(w, 60))
        assertEquals("2 hours", TopicWords.foldAfter(w, 120))
        assertEquals("90 minutes", TopicWords.foldAfter(w, 90))
        assertEquals("7 days", TopicWords.settleAfter(w, 7))
        assertEquals("1 day", TopicWords.settleAfter(w, 1))
    }

    @Test fun topicNamesJoinWithCommasAndAnd() {
        assertEquals("topics", TopicWords.names(emptyList(), "and", "topics"))
        assertEquals("Taxes", TopicWords.names(listOf("Taxes"), "and", "topics"))
        assertEquals("Taxes and Portfolio", TopicWords.names(listOf("Taxes", "Portfolio"), "and", "topics"))
        assertEquals("A, B and C", TopicWords.names(listOf("A", "B", "C"), "and", "topics"))
    }

    @Test fun onlyTheTopicGuardsReasonsGetOurWords() {
        assertNotNull(TopicWords.rejectionRes("edit_blocked_by_topics"))
        assertNotNull(TopicWords.rejectionRes("edit_drops_topic_messages"))
        assertNull(TopicWords.rejectionRes("busy"))
    }
}
