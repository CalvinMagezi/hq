package example.hq.spike.data

import example.hq.spike.ui.helpers.AnswerWords
import example.hq.spike.ui.inbox.InboxWords
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class AskLineTest {
    @get:Rule val dir = TemporaryFolder()
    private fun box() = ChatOutbox(File(dir.root, "chat_outbox.json")) { 1_000L }

    @Test fun theReplyOfAnAnswerWithNoSentenceHoldsNoLine() {
        assertNull(AskLine.parse("""{"ok":true,"status":"answered"}""").send)
        assertNull(AskLine.parse("").send)
        assertNull(AskLine.parse(null).send)
        assertNull(AskLine.parse("not json").send)
        assertNull(AskLine.parse("""{"send":null,"refused":null}""").send)
        assertNull(AskLine.parse("""{"send":7}""").send)
        assertNull(AskLine.parse("""{"send":"   "}""").send)
    }

    @Test fun theSentenceIsTrimmedAndBounded() {
        assertEquals("Start the night until 07:00.", AskLine.parse("""{"ok":true,"send":"  Start the night until 07:00.  "}""").send)
        assertEquals(AskLine.MAX, AskLine.parse("""{"send":"${"x".repeat(AskLine.MAX + 40)}"}""").send!!.length)
    }

    @Test fun aRefusalWinsAndNothingIsSent() {
        val line = AskLine.parse("""{"ok":true,"send":"Start the night.","refused":"The night cannot start: no helper has room."}""")
        assertEquals("The night cannot start: no helper has room.", line.refused)
        assertNull(line.toSend)
    }

    @Test fun theSameAskMakesTheSameClientIdSoARepeatIsDropped() {
        assertEquals(AskLine.clientId("ask-9"), AskLine.clientId("ask-9"))
        assertTrue(AskLine.clientId("ask-9") != AskLine.clientId("ask-10"))
    }

    @Test fun theSentenceWaitsInTheOutboxForTheMainChatUnderThatId() {
        val b = box()
        assertEquals(AskLine.Sent.Queued, AskLine.queue(b, "main", "ask-9", "Start the night.", 5L))
        val e = b.all().single()
        assertEquals("local-ask-ask-9", e.clientId)
        assertEquals("main", e.threadId)
        assertEquals("Start the night.", e.content)
        assertEquals("Start the night.", e.text)
        // Queued twice for the same ask, it is still one message.
        AskLine.queue(b, "main", "ask-9", "Start the night.", 6L)
        assertEquals(1, b.all().size)
    }

    @Test fun withNoMainChatTheSentenceIsNeverPutInANewOne() {
        val b = box()
        assertEquals(AskLine.Sent.NotSent, AskLine.queue(b, null, "ask-9", "Start the night.", 5L))
        assertTrue(b.all().isEmpty())
    }

    @Test fun aFullOutboxSaysNotSent() {
        val b = box()
        repeat(ChatOutbox.LIMIT) { b.add(ChatOutbox.Entry("m$it", "main", "c", "t", emptyList(), 1L)) }
        assertEquals(AskLine.Sent.NotSent, AskLine.queue(b, "main", "ask-9", "Start the night.", 5L))
    }

    @Test fun theNoticeAndTheLineSayWhatHappened() {
        val say = { sent: AskLine.Sent, refused: String? -> AnswerWords.askSaid(sent, refused, "Answer sent", "HQ is carrying on.", "Answered. Open HQ to send your message.") }
        assertEquals("HQ is carrying on.", say(AskLine.Sent.Nothing, null).body)
        assertEquals("HQ is carrying on.", say(AskLine.Sent.Queued, null).body)
        assertEquals("Answered. Open HQ to send your message.", say(AskLine.Sent.NotSent, null).body)
        assertEquals("No helper has room.", say(AskLine.Sent.Refused, "No helper has room.").body)
        assertEquals("Answered, but not sent", InboxWords.askAnswered(AskLine.Sent.NotSent, null, "You answered: Go", "Answered, but not sent"))
        assertEquals("No helper has room.", InboxWords.askAnswered(AskLine.Sent.Refused, "No helper has room.", "You answered: Go", "x"))
        assertEquals("You answered: Go", InboxWords.askAnswered(AskLine.Sent.Queued, null, "You answered: Go", "x"))
    }
}
