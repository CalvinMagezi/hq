package example.hq.spike.ui.chat

import example.hq.spike.data.ChatEvent
import example.hq.spike.data.StoredMessage
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Messages that wait on the phone: what the chat shows, and when Send is on (wave-4/01-offline.md rule 7). */
class ChatQueueTest {
    private fun waiting(id: String, refused: String? = null, waited: Boolean = false) =
        UiMessage(id, Speaker.User, "text $id", queued = true, refused = refused, waited = waited)

    @Test
    fun aWaitingMessageSaysWhyItWaits() {
        val msgs = listOf(waiting("w"))
        assertEquals(SendStatus.WaitOffline, MessageSendState.statusFor(msgs, "w", offline = true, running = true))
        assertEquals(SendStatus.WaitReply, MessageSendState.statusFor(msgs, "w", offline = false, running = true))
        assertEquals(SendStatus.WaitNext, MessageSendState.statusFor(msgs, "w"))
        assertEquals(SendStatus.Refused, MessageSendState.statusFor(listOf(waiting("w", refused = "No.")), "w", offline = true))
        assertEquals(SendStatus.Waited, MessageSendState.statusFor(listOf(waiting("w", waited = true)), "w"))
    }

    @Test
    fun waitingMessagesSitAtTheEndInTheOrderWritten() {
        val saved = UiMessage("m1", Speaker.User, "hello")
        val out = MessageSendState.withQueued(listOf(saved), listOf(waiting("a"), waiting("b")), emptySet())
        assertEquals(listOf("m1", "a", "b"), out.map { it.id })
        // Drawn again from the outbox, nothing is doubled.
        assertEquals(listOf("m1", "a", "b"), MessageSendState.withQueued(out, listOf(waiting("a"), waiting("b")), emptySet()).map { it.id })
    }

    @Test
    fun aMessageThatLeftTheOutboxShowsSendingUnlessItWasRemoved() {
        val shown = listOf(waiting("a"), waiting("b"))
        val out = MessageSendState.withQueued(shown, emptyList(), removedIds = setOf("b"))
        assertEquals(listOf("a"), out.map { it.id })
        assertTrue(out.single().sending)
        assertFalse(out.single().queued)
    }

    @Test
    fun hqsCopyReplacesTheWaitingMessageEvenIfItLeftTheListFirst() {
        val saved = StoredMessage("m9", "t1", "user", "hi", "x", emptyList(), false)
        val s = ChatUiState(threadId = "t1", messages = listOf(UiMessage("m1", Speaker.User, "earlier")))
        val out = ChatReducer.apply(s, ChatEvent.TurnStart("t1", "local-a", saved), setOf("local-a"))
        assertEquals(listOf("m1", "m9"), out.messages.map { it.id })
    }

    @Test
    fun sendStaysOnOfflineAndBehindARunningReplyButNotForAnEdit() {
        val typed = ChatUiState(draft = "later please")
        assertTrue(typed.copy(connected = false, offline = true).canSend)
        assertTrue(typed.copy(live = LiveReply()).canSend)
        assertFalse(typed.copy(live = LiveReply(), editing = "m1").canSend)
        assertFalse("starting or stopped: the draft stays, Send is off", typed.copy(connected = false).canSend)
    }

    @Test
    fun stopAndSendSitSideBySideWhileHqWorks() {
        assertEquals(SendKey.StopAndSend, ChatSlot.sendKey(running = true, draft = "next", hasAttachments = false, canQueue = true))
        assertEquals(SendKey.Stop, ChatSlot.sendKey(running = true, draft = "", hasAttachments = false, canQueue = true))
        assertEquals(SendKey.Stop, ChatSlot.sendKey(running = true, draft = "edit", hasAttachments = true, canQueue = false))
    }

    @Test
    fun hqsRepeatAnswerIsRead() {
        val e = ChatEvent.parse("""{"type":"chat_duplicate","thread_id":"t1","client_id":"local-a","message_id":"m3"}""")
        assertEquals(ChatEvent.Duplicate("local-a", "t1", "m3"), e)
    }
}
