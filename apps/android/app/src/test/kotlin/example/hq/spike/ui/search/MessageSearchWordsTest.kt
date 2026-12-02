package example.hq.spike.ui.search

import example.hq.spike.data.MessageHit
import example.hq.spike.data.SnippetPart
import example.hq.spike.testing.testWords
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.time.Instant
import java.time.ZoneOffset

@RunWith(RobolectricTestRunner::class)
class MessageSearchWordsTest {
    private val w = testWords()
    private val now = Instant.parse("2026-12-02T12:00:00Z")

    private fun hit(role: String = "user", via: String = "android", at: String = "2026-12-02T08:00:00Z", folded: Boolean = false, inMain: Boolean = true, title: String = "") =
        MessageHit("m", "t", title, inMain, role, at, via, folded, listOf(SnippetPart("pay the ", false), SnippetPart("bursar", true)))

    @Test fun theLineSaysWhoWhenAndWhereItWasWritten() {
        val line = SearchWords.messageLine(w, hit(), now)
        assertTrue(line, line.startsWith("You · "))
        assertTrue(line, line.endsWith(" · Phone"))
        assertTrue(SearchWords.messageLine(w, hit(role = "assistant", via = "telegram"), now).let { it.startsWith("HQ · ") && it.endsWith("Telegram") })
    }

    @Test fun anUnknownAppAddsNothingAndFoldedAndEarlierChatsAreSaid() {
        val plain = SearchWords.messageLine(w, hit(via = ""), now)
        assertFalse(plain, plain.contains("Phone") || plain.contains("Web"))
        val marked = SearchWords.messageLine(w, hit(folded = true, inMain = false, title = "School fees"), now)
        assertTrue(marked, marked.contains("Folded"))
        assertTrue(marked, marked.endsWith("Earlier chat: School fees"))
        assertFalse(SearchWords.messageLine(w, hit(inMain = false, title = ""), now).contains("Earlier chat"))
    }

    @Test fun aMessageFromAnEarlierYearShowsItsYear() {
        val at = Instant.parse("2025-01-20T10:00:00Z")
        assertTrue(SearchWords.needsYear(at, now, ZoneOffset.UTC))
        assertFalse(SearchWords.needsYear(Instant.parse("2026-01-20T10:00:00Z"), now, ZoneOffset.UTC))
        assertTrue(SearchWords.messageLine(w, hit(at = "2025-01-20T10:00:00Z"), now).contains("2025"))
    }

    @Test fun anUnreadableTimeIsLeftOutNotShownAsGarbage() {
        assertEquals("You · Phone", SearchWords.messageLine(w, hit(at = "later"), now))
    }

    @Test fun messagesCountInTheChatsChipAndAreNotNothing() {
        val ui = SearchUi(query = "bursar", messages = listOf(hit(), hit()))
        assertEquals("Chats 2", SearchWords.chip(w, ui, SearchScope.Chats))
        assertEquals("All 2", SearchWords.chip(w, ui, SearchScope.All))
        assertFalse(SearchWords.noMatch(ui.copy(scope = SearchScope.Chats)))
        assertTrue(SearchWords.noMatch(SearchUi(query = "bursar", scope = SearchScope.Chats)))
    }

    @Test fun theSnippetBoldsOnlyTheMatchedWords() {
        val text = snippetText(hit().snippet)
        assertEquals("pay the bursar", text.text)
        assertEquals(1, text.spanStyles.size)
        assertEquals(8, text.spanStyles[0].start)
        assertEquals(14, text.spanStyles[0].end)
    }
}
