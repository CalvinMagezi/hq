package example.hq.spike.data

import example.hq.spike.ui.chat.ChatPlace
import example.hq.spike.ui.chat.ChatReducer
import example.hq.spike.ui.chat.ChatSlot
import example.hq.spike.ui.chat.ChatUiState
import example.hq.spike.ui.chat.LiveReply
import example.hq.spike.ui.chat.MessageSendState
import example.hq.spike.ui.chat.SendKey
import example.hq.spike.ui.chat.SendStatus
import example.hq.spike.ui.chat.Speaker
import example.hq.spike.ui.chat.UiMessage
import example.hq.spike.ui.chat.blocks.Attachment
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** A job sent beside a running reply: how it is sent, and how its card and answer reach the chat. */
class StreamTest {
    @get:Rule val dir = TemporaryFolder()
    private var clock = 5_000_000L
    private val sent = mutableListOf<String>()
    private val box by lazy { ChatOutbox(File(dir.root, "chat_outbox.json")) { clock } }
    private val sender by lazy { ChatOutboxSender(box, send = { e -> sent += e.clientId; true }) { clock } }

    private fun job(id: String, files: List<Attachment> = emptyList()) = ChatOutbox.Entry(id, "main", id, id, files, clock, newStream = true)
    private fun plain(id: String, files: List<Attachment> = emptyList()) = ChatOutbox.Entry(id, "main", id, id, files, clock)
    private val picture = listOf(Attachment("a.png", "/a.png", "image/png", 3L))
    private fun replying() = sender.onEvent(ChatEvent.TurnStart("main", "earlier", null))

    private fun update(line: String) = ChatEvent.parse(line) as ChatEvent.StreamUpdate
    private val started = """{"type":"stream_update","thread_id":"main","stream_thread_id":"s1","message_id":"m2","title":"Book the hall","status":"running","client_id":"local-1",
        "user_message":{"message_id":"m2","thread_id":"main","role":"user","content":"Book the hall","meta":{"stream":{"thread_id":"s1","title":"Book the hall","status":"running"}}},"reply":null}"""
    private val done = """{"type":"stream_update","thread_id":"main","stream_thread_id":"s1","message_id":"m2","title":"Book the hall","status":"done","client_id":null,"user_message":null,
        "reply":{"message_id":"m3","thread_id":"main","role":"assistant","content":"Booked.","reply_to":"m2","meta":{"stream":{"thread_id":"s1","title":"Book the hall","status":"done"}}}}"""

    @Test
    fun theFrameAsksForAJobOnlyWhenOneIsWanted() {
        val asked = ChatConnection.chatFrame("hi", "main", "c1", null, emptyList(), null, marks = SendMarks(newStream = true))
        assertTrue(asked.getBoolean("new_stream"))
        assertFalse(ChatConnection.chatFrame("hi", "main", "c1", null, emptyList(), null).has("new_stream"))
    }

    @Test
    fun aNewJobGoesAtOnceEvenWithFilesAndPastWhatWaitsForTheReply() {
        sender.setReady(true)
        replying()
        box.add(plain("waits", picture))
        box.add(job("job", picture))
        sender.pump()
        assertEquals(listOf("job"), sent)
        sender.onEvent(ChatEvent.StreamUpdate("main", "m9", StreamMark("s1", "job", StreamStatus.Running), "job", null, null))
        assertEquals(listOf("waits"), box.all().map { it.clientId })
    }

    @Test
    fun withNoRoomANewJobWaitsForOneToEndAndHoldsNothingElseBack() {
        sender.setReady(true)
        replying()
        box.add(job("fourth"))
        sender.pump()
        sender.onEvent(ChatEvent.Rejected("fourth", "main", "three jobs already", running = true))
        assertEquals(listOf("fourth"), sent)
        box.add(plain("add"))
        sender.pump()
        assertEquals("a message for the running reply still goes", listOf("fourth", "add"), sent)
        sender.onEvent(ChatEvent.SteerAccepted("main", "add", "add"))
        sender.onEvent(ChatEvent.StreamUpdate("main", "m1", StreamMark("s0", "first", StreamStatus.Done), null, null, null))
        assertEquals(listOf("fourth", "add", "fourth"), sent)
    }

    @Test
    fun aWaitingJobIsKeptAsAJobAcrossARestartAndIsNotSaidToWaitForTheReply() {
        box.add(job("j"))
        assertTrue(ChatOutbox(File(dir.root, "chat_outbox.json")) { clock }.all().single().newStream)
        val bubble = UiMessage("local-j", Speaker.User, "x", queued = true, newStream = true)
        assertEquals(SendStatus.WaitNext, MessageSendState.statusFor(listOf(bubble), "local-j", running = true))
    }

    @Test
    fun theCardGoesOnTheSentMessageAndTheAnswerFollowsWhileTheReplyGoesOn() {
        val live = LiveReply(text = "still writing")
        val before = ChatUiState(threadId = "main", live = live, messages = listOf(UiMessage("local-1", Speaker.User, "Book the hall", queued = true, newStream = true)))
        val carded = ChatReducer.apply(before, update(started), setOf("local-1"))
        assertEquals(listOf("m2"), carded.messages.map { it.id })
        assertEquals(StreamStatus.Running, carded.messages.single().stream?.status)
        val answered = ChatReducer.apply(carded, update(done), emptySet())
        assertEquals(listOf("m2", "m3"), answered.messages.map { it.id })
        assertEquals(listOf(StreamStatus.Done, StreamStatus.Done), answered.messages.map { it.stream?.status })
        assertEquals("m2", answered.messages.last().replyTo)
        assertEquals(live, answered.live)
        assertEquals("a repeat adds nothing", 2, ChatReducer.apply(answered, update(done), emptySet()).messages.size)
        assertEquals("another chat is left alone", before.copy(threadId = "other"), ChatReducer.apply(before.copy(threadId = "other"), update(started), emptySet()))
    }

    @Test
    fun aJobHqSplitOffKeepsItsCardAsItMovesOn() {
        val line = StreamMark("s1", "Price the tents", StreamStatus.Running, started = true)
        val before = ChatUiState(threadId = "main", messages = listOf(UiMessage("h1", Speaker.Reply, "Split off to run beside this: Price the tents", stream = line)))
        val ended = ChatReducer.apply(before, ChatEvent.StreamUpdate("main", "h1", StreamMark("s1", "Price the tents", StreamStatus.Done), null, null, null), emptySet())
        assertEquals(StreamStatus.Done, ended.messages.single().stream?.status)
        assertEquals(true, ended.messages.single().stream?.started)
    }

    @Test
    fun sendStartsAJobInTheMainChatUnlessSomethingThereAsksOrTheOwnerChoseToAdd() {
        val busy = ChatUiState(threadId = "main", live = LiveReply())
        assertTrue(busy.beside)
        assertFalse(busy.copy(asksOwner = true).beside)
        assertTrue(busy.copy(asksOwner = true, besideChosen = true).beside)
        assertFalse(busy.copy(besideChosen = false).beside)
        for (elsewhere in listOf(busy.copy(live = null), busy.copy(earlier = true), busy.copy(offRecord = true), busy.copy(replyingTo = "m1"), busy.copy(editing = "m1"), busy.copy(offline = true))) {
            assertFalse(elsewhere.canBeside)
        }
        assertNull("the choice lasts as long as the reply", ChatReducer.apply(busy.copy(besideChosen = false), ChatEvent.TurnEnd("main", "r", false), emptySet()).besideChosen)
        assertEquals(SendKey.StopAndSend, ChatSlot.sendKey(running = true, draft = "", hasAttachments = true, canQueue = true, beside = true))
        assertEquals(SendKey.Stop, ChatSlot.sendKey(running = true, draft = "", hasAttachments = true, canQueue = true))
    }

    @Test
    fun aJobsOwnChatIsNotAnEarlierChatToAddTo() {
        val mark = StreamMark("s1", "Book the hall", StreamStatus.Running)
        val there = ChatPlace.opened(ChatUiState(threadId = "main", live = LiveReply()), "s1", null, "main", "", mark)
        assertEquals(mark, there.job)
        assertFalse(there.copy(live = LiveReply()).canBeside)
        assertEquals(StreamStatus.Done, ChatReducer.apply(there, update(done), emptySet()).job?.status)
        assertNull(ChatPlace.opened(there, "main", null, "main", "").job)
    }
}
