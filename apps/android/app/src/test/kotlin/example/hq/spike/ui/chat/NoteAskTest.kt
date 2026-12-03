package example.hq.spike.ui.chat

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The answer to a question asked from a note page is found in the thread. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class NoteAskTest {
    private fun user(id: String, text: String) = UiMessage(id, Speaker.User, text)
    private fun reply(id: String, text: String) = UiMessage(id, Speaker.Reply, text)

    private val ask = NoteAsk("Projects/Supplier quotes/Quote.md", "Summarize")

    @Test fun nothingAskedIsNoCard() {
        assertNull(NoteAsks.card(listOf(user("1", "hello"), reply("2", "hi")), null))
    }

    @Test fun aQuestionNotInTheThreadYetIsWaiting() {
        val card = NoteAsks.card(listOf(user("1", "hello"), reply("2", "hi")), ask)!!
        assertEquals(AskReply.Waiting, card.reply)
        assertEquals("Summarize", card.question)
    }

    @Test fun aQuestionWithNoAnswerYetIsWaiting() {
        assertEquals(AskReply.Waiting, NoteAsks.card(listOf(reply("0", "earlier"), user("1", "Summarize")), ask)!!.reply)
    }

    @Test fun theFirstReplyAfterTheQuestionIsTheAnswer() {
        val card = NoteAsks.card(listOf(reply("0", "an earlier reply"), user("1", "Summarize"), reply("2", "The new quote is lower."), reply("3", "More.")), ask)!!
        assertEquals(AskReply.Answered("The new quote is lower."), card.reply)
    }

    @Test fun theSameQuestionAskedTwiceReadsTheLatest() {
        val card = NoteAsks.card(listOf(user("1", "Summarize"), reply("2", "Old answer."), user("3", "Summarize"), reply("4", "New answer.")), ask)!!
        assertEquals(AskReply.Answered("New answer."), card.reply)
    }

    @Test fun aQuestionSentWithTheNoteAttachedStillMatches() {
        val card = NoteAsks.card(listOf(user("1", "[Note: Quote]\n\nSummarize"), reply("2", "Done.")), ask)!!
        assertEquals(AskReply.Answered("Done."), card.reply)
    }

    @Test fun aBlankReplyIsNotAnAnswer() {
        assertEquals(AskReply.Waiting, NoteAsks.card(listOf(user("1", "Summarize"), reply("2", "  ")), ask)!!.reply)
    }

    @Test fun theCardKeepsTheNoteItWasAskedFrom() {
        assertEquals(ask.path, NoteAsks.card(emptyList(), ask)!!.path)
    }

    @Test fun aLongAnswerIsQuotedShortAndOnOneLine() {
        val quote = NoteAsks.quote("First line.\n\n" + "word ".repeat(100))
        assertTrue(quote.length <= NoteAsks.QUOTE_CHARS)
        assertTrue(!quote.contains('\n'))
        assertTrue(quote.endsWith("…"))
        assertEquals("Short answer.", NoteAsks.quote("Short answer."))
    }
}
