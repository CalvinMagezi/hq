package example.hq.spike.ui.chat

import example.hq.spike.data.ChatEvent
import example.hq.spike.data.StoredMessage
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MessageMarksTest {
    @Test fun aSwipeMovesRightOnlyAndSlowsPastTheTrigger() {
        assertEquals(0f, SwipeReply.follow(0f, -30f, 64f, 96f))
        assertEquals(40f, SwipeReply.follow(0f, 40f, 64f, 96f))
        assertEquals(68f, SwipeReply.follow(64f, 10f, 64f, 96f))
        assertEquals(96f, SwipeReply.follow(90f, 100f, 64f, 96f))
        assertFalse(SwipeReply.fires(63f, 64f))
        assertTrue(SwipeReply.fires(64f, 64f))
    }

    @Test fun aQuoteIsOneShortLine() {
        assertEquals("one two", QuoteWords.snippet("one\n\n two "))
        val long = QuoteWords.snippet("a".repeat(200), max = 10)
        assertEquals(10, long.length)
        assertTrue(long.endsWith("…"))
    }

    @Test fun aQuoteReadsAsTheMessageDoesWithoutItsMarks() {
        assertEquals("Two things: the backup check and the roadmap.", QuoteWords.snippet("Two things: the **backup** check and the [[Notes/Roadmap.md|roadmap]]."))
        // A mark cut in half by the length limit does not show either.
        assertFalse(QuoteWords.snippet("a ".repeat(30) + "**" + "bold ".repeat(200) + "**").contains("*"))
    }

    @Test fun aStarFromAnotherDeviceMarksTheMessage() {
        val s = ChatUiState(threadId = "t1", messages = listOf(UiMessage("m1", Speaker.User, "hi")))
        val on = ChatReducer.apply(s, ChatEvent.Starred("t1", "m1", "2026-12-02T10:00:00Z"), emptySet())
        assertTrue(on.messages.single().starred)
        assertFalse(ChatReducer.apply(on, ChatEvent.Starred("t1", "m1", null), emptySet()).messages.single().starred)
        // Another chat's star leaves this one alone.
        assertFalse(ChatReducer.apply(s, ChatEvent.Starred("t2", "m1", "x"), emptySet()).messages.single().starred)
    }

    @Test fun theSavedQuestionKeepsItsMarks() {
        val saved = StoredMessage("m1", "t1", "user", "hi", "x", emptyList(), false, replyTo = "m0", offRecord = true)
        val s = ChatUiState(messages = listOf(UiMessage("c1", Speaker.User, "hi", sending = true)))
        val out = ChatReducer.apply(s, ChatEvent.TurnStart("t1", "c1", saved), setOf("c1"))
        val m = out.messages.single()
        assertEquals("m0", m.replyTo)
        assertTrue(m.offRecord)
    }

    @Test fun hqsReplyToAnOffTheRecordMessageIsOffTheRecord() {
        val s = ChatUiState(threadId = "t1", live = LiveReply(text = "ok"), messages = listOf(UiMessage("m1", Speaker.User, "hi", offRecord = true)))
        val out = ChatReducer.apply(s, ChatEvent.TurnEnd("t1", "r1", false), emptySet())
        assertTrue(out.messages.last().offRecord)
        val plain = s.copy(messages = listOf(UiMessage("m1", Speaker.User, "hi")))
        assertFalse(ChatReducer.apply(plain, ChatEvent.TurnEnd("t1", "r1", false), emptySet()).messages.last().offRecord)
    }

    @Test fun theStarFrameIsRead() {
        val e = ChatEvent.parse("""{"type":"message_starred","thread_id":"t1","message_id":"m1","starred_at":null}""")
        assertEquals(ChatEvent.Starred("t1", "m1", null), e)
    }
}
