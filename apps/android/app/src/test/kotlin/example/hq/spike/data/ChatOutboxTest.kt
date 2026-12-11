package example.hq.spike.data

import example.hq.spike.ui.chat.blocks.Attachment
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class ChatOutboxTest {
    @get:Rule val dir = TemporaryFolder()
    private var clock = 1_000_000L
    private fun box(f: File = File(dir.root, "chat_outbox.json")) = ChatOutbox(f) { clock }
    private fun entry(id: String, thread: String? = "t1", at: Long = clock) =
        ChatOutbox.Entry(id, thread, "content $id", "text $id", emptyList(), at)

    @Test
    fun whatWaitsIsStillThereAfterTheAppStartsAgain() {
        val f = File(dir.root, "chat_outbox.json")
        val b = box(f)
        b.add(entry("a").copy(files = listOf(Attachment("p.jpg", "_uploads/p.jpg", "image/jpeg", 12))))
        b.add(entry("b", thread = null))
        val again = box(f).all()
        assertEquals(listOf("a", "b"), again.map { it.clientId })
        assertEquals("_uploads/p.jpg", again[0].files.single().path)
        assertNull(again[1].threadId)
    }

    @Test
    fun aSpokenQuestionStaysSpokenAfterTheAppStartsAgain() {
        val f = File(dir.root, "chat_outbox.json")
        box(f).add(entry("v").copy(source = "voice"))
        box(f).add(entry("t"))
        val again = box(f).all()
        assertEquals("voice", again[0].source)
        assertNull(again[1].source)
    }

    @Test
    fun aMessageFromAnotherAppStaysMarkedAfterTheAppStartsAgain() {
        val f = File(dir.root, "chat_outbox.json")
        box(f).add(entry("s").copy(shared = "Chrome"))
        box(f).add(entry("u").copy(shared = ""))
        box(f).add(entry("t"))
        val again = box(f).all().associateBy { it.clientId }
        assertEquals("Chrome", again.getValue("s").shared)
        assertEquals("", again.getValue("u").shared)
        assertNull(again.getValue("t").shared)
    }

    @Test
    fun theTopicAMessageWasWrittenInsideSurvivesARestart() {
        val f = File(dir.root, "chat_outbox.json")
        box(f).add(entry("a").copy(topic = "t1"))
        box(f).add(entry("b"))
        val again = box(f).all()
        assertEquals("t1", again[0].topic)
        assertNull(again[1].topic)
    }

    @Test
    fun theHundredAndFirstMessageIsRefusedAndNothingIsDropped() {
        val b = box()
        repeat(ChatOutbox.LIMIT) { assertEquals(ChatOutbox.Added.Ok, b.add(entry("m$it"))) }
        assertEquals(ChatOutbox.Added.Full, b.add(entry("over")))
        assertEquals(ChatOutbox.LIMIT, b.all().size)
        assertFalse(b.all().any { it.clientId == "over" })
    }

    @Test
    fun anEmptyOutboxLeavesNoFile() {
        val f = File(dir.root, "chat_outbox.json")
        val b = box(f)
        b.add(entry("a"))
        assertTrue(f.exists())
        b.remove("a")
        assertFalse(f.exists())
    }

    @Test
    fun aFileThatCannotBeReadIsSetAsideNotOverwritten() {
        val f = File(dir.root, "chat_outbox.json").apply { writeText("{not json") }
        val b = box(f)
        assertTrue(b.all().isEmpty())
        assertTrue(File(f.path + ".bad").exists())
    }

    @Test
    fun theMessagesOfANewChatFollowTheFirstOneIntoTheChatItMade() {
        val b = box()
        b.add(entry("a", thread = null))
        b.add(entry("b", thread = null))
        b.add(entry("c", thread = "other"))
        b.remove("a")
        b.bindNewChat("t9")
        assertEquals(listOf("t9", "other"), b.all().map { it.threadId })
    }

    @Test
    fun sendNowOnAHeldMessageStartsItsDayAgain() {
        val b = box()
        b.add(entry("a"))
        clock += ChatOutbox.MAX_AGE_MS
        assertTrue(b.all().single().waited(clock))
        b.retry("a")
        assertFalse(b.all().single().waited(clock))
    }

    @Test
    fun tryAgainForgetsWhyHqRefusedIt() {
        val b = box()
        b.add(entry("a"))
        b.fail("a", "HQ Lite does not answer chats.")
        assertEquals("HQ Lite does not answer chats.", b.all().single().failure)
        b.retry("a")
        assertNull(b.all().single().failure)
    }
}
