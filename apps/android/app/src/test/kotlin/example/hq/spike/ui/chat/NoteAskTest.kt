package example.hq.spike.ui.chat

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** A question asked from a note is a thread message that names the note, so its card is read from the thread. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class NoteAskTest {
    private val quote = "Projects/Supplier quotes/Quote.md"
    private val other = "Journal/2026-10-21.md"

    private fun user(id: String, text: String, notSent: Boolean = false, refused: String? = null) = UiMessage(id, Speaker.User, text, notSent = notSent, refused = refused)
    private fun reply(id: String, text: String) = UiMessage(id, Speaker.Reply, text)
    private fun asked(id: String, path: String, words: String) = user(id, NoteAsks.askText(path, words))

    @Test fun theMessageIsThePathInBackticksThenABlankLineThenTheWords() {
        // The web builds the same text, so a question asked on either screen is found by the other.
        assertEquals("`Projects/Supplier quotes/Quote.md`\n\nSummarize", NoteAsks.askText(quote, "  Summarize "))
    }

    @Test fun aMessageWrittenThatWayGivesBackTheNoteAndTheWords() {
        assertEquals(quote to "Summarize", NoteAsks.parse(NoteAsks.askText(quote, "Summarize")))
        assertEquals(quote to "What is next?\nAnd by when?", NoteAsks.parse("`$quote`\n\nWhat is next?\nAnd by when?"))
        assertEquals(quote to "Summarize", NoteAsks.parse("`$quote`\r\n\r\nSummarize"))
    }

    @Test fun anyOtherMessageIsNotAnAsk() {
        assertNull(NoteAsks.parse("Summarize"))
        assertNull(NoteAsks.parse("`$quote`"))
        assertNull(NoteAsks.parse("`$quote`\n\n   "))
        assertNull(NoteAsks.parse("`$quote` what does this say?"))
        assertNull(NoteAsks.parse("`val x = 1`\n\nwhy does this fail?"))
        assertNull(NoteAsks.parse("hello `$quote`\n\nSummarize"))
    }

    @Test fun nothingAskedIsNoCard() {
        assertTrue(NoteAsks.cards(listOf(user("1", "hello"), reply("2", "hi"))).isEmpty())
        assertTrue(NoteAsks.cards(emptyList()).isEmpty())
    }

    @Test fun aQuestionWithNoAnswerYetIsWaiting() {
        val card = NoteAsks.cards(listOf(reply("0", "earlier"), asked("1", quote, "Summarize"))).single()
        assertEquals(AskReply.Waiting, card.reply)
        assertEquals("Summarize", card.question)
        assertEquals(quote, card.path)
    }

    @Test fun theFirstReplyAfterTheQuestionIsTheAnswer() {
        val card = NoteAsks.cards(listOf(reply("0", "an earlier reply"), asked("1", quote, "Summarize"), reply("2", "The new quote is lower."), reply("3", "More."))).single()
        assertEquals(AskReply.Answered("The new quote is lower."), card.reply)
    }

    @Test fun theLatestQuestionAboutANoteIsTheOneShown() {
        val card = NoteAsks.cards(listOf(asked("1", quote, "Summarize"), reply("2", "Old answer."), asked("3", quote, "What next?"), reply("4", "New answer."))).single()
        assertEquals("What next?", card.question)
        assertEquals(AskReply.Answered("New answer."), card.reply)
    }

    @Test fun eachNoteKeepsItsOwnQuestionAndAnswer() {
        val cards = NoteAsks.cards(listOf(asked("1", quote, "Summarize"), reply("2", "About the quote."), asked("3", other, "Draft a reply"), reply("4", "About the day.")))
        assertEquals(2, cards.size)
        assertEquals(AskReply.Answered("About the quote."), NoteAsks.cardFor(cards, quote)!!.reply)
        assertEquals(AskReply.Answered("About the day."), NoteAsks.cardFor(cards, other)!!.reply)
        assertNull(NoteAsks.cardFor(cards, "Other.md"))
    }

    @Test fun aBlankReplyIsNotAnAnswer() {
        assertEquals(AskReply.Waiting, NoteAsks.cards(listOf(asked("1", quote, "Summarize"), reply("2", "  "))).single().reply)
    }

    @Test fun aQuestionThatDidNotLeaveThePhoneSaysSo() {
        val sent = user("1", NoteAsks.askText(quote, "Summarize"), notSent = true)
        assertEquals(AskReply.NotSent, NoteAsks.cards(listOf(sent)).single().reply)
        val refused = user("1", NoteAsks.askText(quote, "Summarize"), refused = "Too long")
        assertEquals(AskReply.NotSent, NoteAsks.cards(listOf(refused)).single().reply)
    }

    @Test fun aQuestionStillOnItsWayIsWaitingNotFailed() {
        val sending = UiMessage("1", Speaker.User, NoteAsks.askText(quote, "Summarize"), sending = true)
        val queued = UiMessage("2", Speaker.User, NoteAsks.askText(other, "Summarize"), queued = true)
        assertEquals(listOf(AskReply.Waiting, AskReply.Waiting), NoteAsks.cards(listOf(sending, queued)).map { it.reply })
    }

    @Test fun aReplyIsNeverTakenForAQuestion() {
        // HQ quoting a note on its first line is an answer, not an ask.
        assertTrue(NoteAsks.cards(listOf(reply("1", NoteAsks.askText(quote, "Summarize")))).isEmpty())
    }

    @Test fun theCardComesBackWhenTheThreadIsLoadedAgain() {
        // After a restart the thread comes from HQ with the same messages, and the card is the same.
        val thread = listOf(asked("1", quote, "Summarize"), reply("2", "The new quote is lower."))
        assertEquals(NoteAsks.cards(thread), NoteAsks.cards(thread.map { it.copy(id = "saved-${it.id}", createdAt = "2026-10-21T08:00:00Z") }))
    }

    @Test fun aLongAnswerIsQuotedShortAndOnOneLine() {
        val quoted = NoteAsks.quote("First line.\n\n" + "word ".repeat(100))
        assertTrue(quoted.length <= NoteAsks.QUOTE_CHARS)
        assertTrue(!quoted.contains('\n'))
        assertTrue(quoted.endsWith("…"))
        assertEquals("Short answer.", NoteAsks.quote("Short answer."))
    }
}
