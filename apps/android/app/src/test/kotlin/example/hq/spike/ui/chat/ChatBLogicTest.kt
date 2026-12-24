package example.hq.spike.ui.chat

import example.hq.spike.data.ChatEvent
import example.hq.spike.data.Connection
import example.hq.spike.data.Offer
import example.hq.spike.data.ToolStep
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ChatBLogicTest {
    private fun reply(id: String = "r1", tools: List<ToolStep> = emptyList(), offer: Offer? = null) =
        UiMessage(id, Speaker.Reply, "Done.", tools = tools, offer = offer)

    @Test fun aFinishedReplyJoinsTheChatAndMarksTheTurnDone() {
        val after = ChatReducer.apply(
            ChatUiState(threadId = "t1", connected = true, messages = listOf(UiMessage("u1", Speaker.User, "hi")), live = LiveReply(text = "Done.")),
            ChatEvent.TurnEnd(threadId = "t1", messageId = "r1", stopped = false),
            emptySet(),
        )
        assertEquals(listOf("u1", "r1"), after.messages.map { it.id })
        assertTrue(after.replyCompletedInSession)
    }

    @Test fun problemBarShowsOnlyForOfflineAndSignedOut() {
        assertEquals(ProblemBar.State.Offline, ProblemBar.forState(Connection.Offline(0)))
        assertEquals(ProblemBar.State.SignedOut, ProblemBar.forState(Connection.ServerSignedOut))
        assertNull(ProblemBar.forState(Connection.Connected))
        assertNull(ProblemBar.forState(Connection.Reconnecting(0)))
    }

    @Test fun failedEarlierMessageKeepsNotSentAfterLaterSendWhileSendingIsLastOnly() {
        val earlierFailed = UiMessage("local-1", Speaker.User, "first", notSent = true)
        val earlierSending = UiMessage("local-1", Speaker.User, "first", sending = true)
        val latest = UiMessage("local-2", Speaker.User, "second", sending = true)

        val withFailedFirst = listOf(earlierFailed, reply("r1"), latest)
        assertEquals(SendStatus.NotSent, MessageSendState.statusFor(withFailedFirst, "local-1"))
        assertEquals(SendStatus.Sending, MessageSendState.statusFor(withFailedFirst, "local-2"))

        val withSendingFirst = listOf(earlierSending, reply("r1"), latest)
        assertNull(MessageSendState.statusFor(withSendingFirst, "local-1"))
        assertEquals(SendStatus.Sending, MessageSendState.statusFor(withSendingFirst, "local-2"))
    }

    @Test fun socketDropFlipsInFlightToNotSentAndReconnectDeduplicatesByClientId() {
        val sending = UiMessage("local-1", Speaker.User, "hello", sending = true)
        val flipped = MessageSendState.failInFlight(listOf(sending))
        assertFalse(flipped.first().sending)
        assertTrue(flipped.first().notSent)

        val savedFromServer = listOf(UiMessage("srv-99", Speaker.User, "hello", clientId = "local-1"))
        val stillUnsaved = MessageSendState.unsavedLocals(flipped, savedFromServer)
        assertTrue(stillUnsaved.isEmpty())

        val otherUnsent = UiMessage("local-2", Speaker.User, "still waiting", notSent = true)
        assertEquals(listOf("local-2"), MessageSendState.unsavedLocals(flipped + otherUnsent, savedFromServer).map { it.id })
    }

    @Test fun beginRetryTransitionsOnceAndBlocksSecondTap() {
        val failed = UiMessage("local-1", Speaker.User, "hello", notSent = true)
        val (firstMsgs, firstTarget) = MessageSendState.beginRetry(listOf(failed), "local-1")
        assertNotNull(firstTarget)
        assertTrue(firstMsgs.first().sending)
        assertFalse(firstMsgs.first().notSent)

        val (_, secondTarget) = MessageSendState.beginRetry(firstMsgs, "local-1")
        assertNull(secondTarget)
    }

    @Test fun aQuestionIsRunAgainFromMemoryOnlyWhenItIsTheOneThatFailed() {
        // HQ's saved copy has its own id, so it is known by its words.
        assertTrue(MessageSendState.isSame("Check the backup\n", UiMessage("m7", Speaker.User, "Check the backup")))
        // A later question that waited behind that reply failed instead: the older one must not go out in its place.
        assertFalse(MessageSendState.isSame("Check the backup", UiMessage("m9", Speaker.User, "And the disk")))
    }

    @Test fun shouldReloadOnRejectOnlyWhenTailWasReplaced() {
        assertTrue(MessageSendState.shouldReloadOnReject(replacedId = "u1", threadId = "t1"))
        assertFalse(MessageSendState.shouldReloadOnReject(replacedId = null, threadId = "t1"))
        assertFalse(MessageSendState.shouldReloadOnReject(replacedId = "u1", threadId = null))
    }

    @Test fun hapticsTickOnlyWhenTouchFeedbackOnAndAnimationsEnabled() {
        assertTrue(ChatHaptics.shouldTick(touchFeedbackEnabled = true, animatorDurationScale = 1.0f))
        assertFalse(ChatHaptics.shouldTick(touchFeedbackEnabled = false, animatorDurationScale = 1.0f))
        assertFalse(ChatHaptics.shouldTick(touchFeedbackEnabled = true, animatorDurationScale = 0.0f))
        assertFalse(ChatHaptics.shouldTick(touchFeedbackEnabled = false, animatorDurationScale = 0.0f))
    }
}
