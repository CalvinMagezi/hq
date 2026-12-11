package example.hq.spike.data

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class ChatOutboxSenderTest {
    @get:Rule val dir = TemporaryFolder()
    private var clock = 5_000_000L
    private val sent = mutableListOf<String>()
    private var linkUp = true
    private val box by lazy { ChatOutbox(File(dir.root, "chat_outbox.json")) { clock } }
    private val sender by lazy { ChatOutboxSender(box, send = { e -> if (linkUp) { sent += e.clientId; true } else false }) { clock } }

    private fun add(id: String, thread: String? = "t1") = box.add(ChatOutbox.Entry(id, thread, id, id, emptyList(), clock))
    private fun started(id: String, thread: String = "t1") = sender.onEvent(ChatEvent.TurnStart(thread, id, null))
    private fun ended(thread: String = "t1") = sender.onEvent(ChatEvent.TurnEnd(thread, "r", false))
    private fun taken(id: String, thread: String = "t1") = sender.onEvent(ChatEvent.SteerAccepted(thread, id, id))

    @Test
    fun nothingGoesWhileOfflineAndEverythingGoesInOrderWhenBack() {
        add("a"); add("b")
        sender.pump()
        assertTrue(sent.isEmpty())
        sender.setReady(true)
        assertEquals(listOf("a"), sent)
        started("a")
        assertEquals("a's reply is running, so b goes into it", listOf("a", "b"), sent)
        taken("b")
        ended()
        assertTrue(box.all().isEmpty())
    }

    @Test
    fun aPlainMessageGoesIntoARunningReplyAtOnceAndLeavesTheOutboxWhenHqHasIt() {
        sender.setReady(true)
        sender.onEvent(ChatEvent.TurnStart("t1", "typed-earlier", null))
        add("next")
        sender.pump()
        assertEquals(listOf("next"), sent)
        taken("next")
        assertTrue(box.all().isEmpty())
    }

    @Test
    fun aMessageWithFilesStillWaitsForTheReplyToEnd() {
        sender.setReady(true)
        sender.onEvent(ChatEvent.TurnStart("t1", "typed-earlier", null))
        box.add(ChatOutbox.Entry("pic", "t1", "pic", "pic", listOf(example.hq.spike.ui.chat.blocks.Attachment("a.png", "/a.png", "image/png", 3L)), clock))
        add("after")
        sender.pump()
        assertTrue("the plain one does not overtake the one with a file", sent.isEmpty())
        ended()
        assertEquals(listOf("pic"), sent)
    }

    @Test
    fun aReplyHqCannotSteerKeepsItsChatWaitingForTheEnd() {
        add("a"); add("b")
        sender.setReady(true)
        assertEquals(listOf("a"), sent)
        sender.onEvent(ChatEvent.Rejected("a", "t1", "busy", running = true))
        sender.pump()
        assertEquals("no loop of resends against a reply that will not take them", listOf("a"), sent)
        ended()
        assertEquals(listOf("a", "a"), sent)
    }

    @Test
    fun aBusyChatDoesNotHoldBackAnotherChat() {
        sender.setReady(true)
        sender.onEvent(ChatEvent.TurnStart("t1", "x", null))
        add("in-t1", "t1"); add("in-t2", "t2")
        sender.pump()
        assertEquals(listOf("in-t1"), sent)
        taken("in-t1")
        assertEquals(listOf("in-t1", "in-t2"), sent)
    }

    @Test
    fun hqSayingTheChatIsBusyKeepsTheMessageForAfterTheReply() {
        add("a")
        sender.setReady(true)
        sender.onEvent(ChatEvent.Rejected("a", "t1", "A reply is still running in this chat.", running = true))
        assertEquals(listOf("a"), box.all().map { it.clientId })
        sender.pump()
        assertEquals(listOf("a"), sent)
        ended()
        assertEquals(listOf("a", "a"), sent)
    }

    @Test
    fun aBusyChatIsAskedAgainAfterAMinuteInCaseItsEndWasMissed() {
        add("a")
        sender.setReady(true)
        sender.onEvent(ChatEvent.Rejected("a", "t1", "busy", running = true))
        clock += ChatOutboxSender.BUSY_RECHECK_MS
        sender.tick()
        assertEquals(listOf("a", "a"), sent)
    }

    @Test
    fun aRefusedMessageStaysWithItsReasonAndHoldsBackItsChatOnly() {
        add("a", "t1"); add("b", "t1"); add("c", "t2")
        sender.setReady(true)
        sender.onEvent(ChatEvent.Rejected("a", "t1", "HQ Lite does not answer chats.", running = false))
        assertEquals("HQ Lite does not answer chats.", box.all().first().failure)
        assertEquals(listOf("a", "c"), sent)
    }

    @Test
    fun aRepeatHqAlreadyHasLeavesTheOutbox() {
        add("a"); add("b", "t2")
        sender.setReady(true)
        sender.onEvent(ChatEvent.Duplicate("a", "t1", "m1"))
        assertEquals(listOf("b"), box.all().map { it.clientId })
        assertEquals(listOf("a", "b"), sent)
    }

    @Test
    fun aSendHqNeverAnsweredGoesAgainWithTheSameId() {
        add("a")
        sender.setReady(true)
        clock += ChatOutboxSender.ACK_TIMEOUT_MS
        sender.tick()
        clock += ChatOutboxSender.RETRY_MS
        sender.tick()
        assertEquals(listOf("a", "a"), sent)
    }

    @Test
    fun theLinkDroppingMidSendSendsItAgainWhenItIsBack() {
        add("a")
        sender.setReady(true)
        sender.setReady(false)
        sender.setReady(true)
        assertEquals(listOf("a", "a"), sent)
    }

    @Test
    fun aClosedSocketWaitsAndTriesAgainLater() {
        add("a")
        linkUp = false
        sender.setReady(true)
        linkUp = true
        sender.pump()
        assertTrue(sent.isEmpty())
        clock += ChatOutboxSender.RETRY_MS
        sender.pump()
        assertEquals(listOf("a"), sent)
    }

    @Test
    fun aMessageHeldForADayIsNotSentUntilSendNow() {
        add("old")
        clock += ChatOutbox.MAX_AGE_MS
        sender.setReady(true)
        assertTrue(sent.isEmpty())
        box.retry("old")
        sender.nudge()
        assertEquals(listOf("old"), sent)
    }

    @Test
    fun aNewChatIsMadeOnceAndItsOtherMessagesGoThere() {
        add("first", null); add("second", null)
        sender.setReady(true)
        assertEquals(listOf("first"), sent)
        started("first", "t7")
        assertEquals(listOf("t7"), box.all().map { it.threadId })
        ended("t7")
        assertEquals(listOf("first", "second"), sent)
    }

    @Test
    fun afterLostFramesTheBusyChatsAreForgotten() {
        add("a")
        sender.setReady(true)
        sender.onEvent(ChatEvent.Rejected("a", "t1", "busy", running = true))
        sender.onEvent(ChatEvent.Lagged(3))
        assertEquals(listOf("a", "a"), sent)
    }
}
