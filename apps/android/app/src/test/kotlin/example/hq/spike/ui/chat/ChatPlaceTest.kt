package example.hq.spike.ui.chat

import example.hq.spike.data.ChatEvent
import example.hq.spike.ui.chat.blocks.Attachment
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

/** What stays and what goes when the chat moves, and a reply joined part way through. */
class ChatPlaceTest {
    private fun said(id: String) = UiMessage(id, Speaker.Reply, id)
    private val file = PendingFile("f1", "content://x", "plan.pdf", 10, "application/pdf", FileStatus.Ready, uploaded = Attachment("plan.pdf", "up/plan.pdf", "application/pdf", 10))
    private val note = ContextRef(ContextRef.Kind.Note, "Notebooks/a.md", "A")

    /** A chat with a half-written message, off the record, answering another one. */
    private val busy = ChatUiState(
        threadId = "main", title = "Main", messages = listOf(said("a"), said("b")), live = LiveReply("so far"), draft = "half a thought", contexts = listOf(note),
        files = listOf(file), replyingTo = "a", offRecord = true, chats = listOf(ChatRow("main", "Main", ""), ChatRow("old", "Old plans", "")),
    )

    private fun land(id: String, hasNewer: Boolean) =
        ChatPlace.landed(busy, id, "main", "kept there", listOf(said("x")), hasOlder = true, hasNewer = hasNewer, focus = Focus("x"), topics = busy.topics)

    @Test fun `a search result in the open chat leaves the box as it was`() {
        val out = land("main", hasNewer = true)
        assertEquals("half a thought", out.draft)
        assertEquals(listOf(file), out.files)
        assertEquals(listOf(note), out.contexts)
        assertEquals("a", out.replyingTo)
        assertTrue("off the record is never switched off by a search", out.offRecord)
        assertEquals(listOf("x"), out.messages.map { it.id })
    }

    @Test fun `an old place holds the reply back and a place at the end keeps it`() {
        assertNull(land("main", hasNewer = true).live)
        assertSame(busy.live, land("main", hasNewer = false).live)
        assertNull(land("old", hasNewer = false).live)
    }

    @Test fun `a search result in another chat takes that chat's draft and nothing else from the box`() {
        val out = land("old", hasNewer = true)
        assertEquals("kept there", out.draft)
        assertEquals("Old plans", out.title)
        assertTrue(out.earlier && out.files.isEmpty() && out.contexts.isEmpty() && out.replyingTo == null && !out.offRecord)
    }

    @Test fun `a search result in a topic's own chat is that topic's place, not an earlier chat`() {
        val ref = example.hq.spike.data.TopicRef("tp", "shop", "Shop website")
        val out = ChatPlace.landed(busy, "th-shop", "main", "", listOf(said("x")), hasOlder = false, hasNewer = false, focus = Focus("x"), topics = busy.topics.copy(chat = ref))
        assertEquals(ref, out.topics.chat)
        assertTrue(!out.earlier)
    }

    @Test fun `opening a topic keeps the search that found it for the way back`() {
        val found = busy.copy(topics = TopicsUi(said = TopicSaid("quote")))
        assertEquals("quote", ChatPlace.opened(found, "th", null, "main", "").topics.said.query)
    }

    @Test fun `another chat opens empty with its own draft`() {
        val out = ChatPlace.opened(busy, "old", null, "main", "kept there")
        assertEquals("old", out.threadId)
        assertTrue(out.messages.isEmpty() && out.earlier && out.live == null && out.files.isEmpty() && !out.offRecord)
        assertEquals("kept there", out.draft)
    }

    @Test fun `a chat joined part way shows the whole reply and the words that follow`() {
        val open = ChatUiState(threadId = "t1", messages = listOf(said("q")))
        var s = ChatReducer.apply(open, ChatEvent.ReplySoFar("t1", true, "The plan has", null), emptySet())
        s = ChatReducer.apply(s, ChatEvent.Text("t1", " three parts."), emptySet())
        assertEquals("The plan has three parts.", s.live?.text)
    }

    @Test fun `the reply so far takes the place of a copy with a hole in it and keeps its steps`() {
        val step = LiveStep(example.hq.spike.data.ToolStep("c1", "task_list", "{}", null, null), done = true)
        val torn = ChatUiState(threadId = "t1", live = LiveReply("The plan parts.", steps = listOf(step)), failed = true)
        val out = ChatReducer.apply(torn, ChatEvent.ReplySoFar("t1", true, "The plan has three parts.", null), emptySet())
        assertEquals("The plan has three parts.", out.live?.text)
        assertEquals(listOf(step), out.live?.steps)
        assertTrue(!out.failed)
    }

    @Test fun `an answer for another chat, or that nothing is running, changes nothing`() {
        val open = ChatUiState(threadId = "t1", live = LiveReply("words"))
        assertSame(open, ChatReducer.apply(open, ChatEvent.ReplySoFar("t2", true, "x", null), emptySet()))
        assertSame(open, ChatReducer.apply(open, ChatEvent.ReplySoFar("t1", false, "", "m9"), emptySet()))
    }
}
