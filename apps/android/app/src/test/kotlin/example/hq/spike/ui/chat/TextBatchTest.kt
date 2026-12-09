package example.hq.spike.ui.chat

import example.hq.spike.data.ChatEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TextBatchTest {
    @Test fun `chunks of one chat go on as one, in the order they came`() {
        val b = TextBatch()
        b.add(ChatEvent.Text("t1", "Hel"))
        b.add(ChatEvent.Text("t1", "lo "))
        b.add(ChatEvent.Text("t1", "there"))
        assertEquals(ChatEvent.Text("t1", "Hello there"), b.take())
    }

    @Test fun `taking empties it, so the same words are never sent twice`() {
        val b = TextBatch()
        b.add(ChatEvent.Text("t1", "a"))
        b.take()
        assertTrue(b.isEmpty)
        assertNull(b.take())
    }

    @Test fun `a chunk for another chat does not join the words held`() {
        val b = TextBatch()
        b.add(ChatEvent.Text("t1", "a"))
        assertTrue(b.accepts(ChatEvent.Text("t1", "b")))
        assertFalse(b.accepts(ChatEvent.Text("t2", "b")))
        b.take()
        assertTrue(b.accepts(ChatEvent.Text("t2", "b")))
    }

    @Test fun `held words reach the reply when they are applied, as if they had come one by one`() {
        val one = ChatReducer.apply(ChatUiState(threadId = "t1", live = LiveReply()), ChatEvent.Text("t1", "ab"), emptySet())
        val b = TextBatch()
        b.add(ChatEvent.Text("t1", "a"))
        b.add(ChatEvent.Text("t1", "b"))
        val batched = ChatReducer.apply(ChatUiState(threadId = "t1", live = LiveReply()), b.take()!!, emptySet())
        assertEquals(one.live, batched.live)
    }
}
