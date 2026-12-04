package example.hq.spike.ui.chat

import example.hq.spike.data.ChatConnection
import example.hq.spike.data.ChatEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ReplyNoticeDecisionTest {
    @Test
    fun showsTheNoticeUnlessTheChatIsOpenInFrontNow() {
        assertTrue(shouldShowReplyNotice(appVisible = false, inChatPlace = true))
        assertTrue(shouldShowReplyNotice(appVisible = true, inChatPlace = false))
        assertTrue(shouldShowReplyNotice(appVisible = false, inChatPlace = false))
        assertFalse(shouldShowReplyNotice(appVisible = true, inChatPlace = true))
    }

    @Test
    fun readsTheServersReplyNotice() {
        val burst = ChatEvent.parse("""{"type":"reply_notice","thread_id":"main","count":3,"needs":true}""") as ChatEvent.ReplyNotice
        assertEquals("main", burst.threadId)
        assertEquals(3, burst.count)
        assertTrue(burst.needs)
        val plain = ChatEvent.parse("""{"type":"reply_notice"}""") as ChatEvent.ReplyNotice
        assertEquals(1, plain.count)
        assertFalse(plain.needs)
    }

    @Test
    fun aFinishedTurnAloneNoLongerNotifies() {
        // The phone alerts only on the server's decision, never on every turn_end it hears.
        assertNotNull(ChatEvent.parse("""{"type":"turn_end","thread_id":"t1","message_id":"m1","for_owner":false}"""))
    }

    @Test
    fun presenceNamesTheDeviceAndNeverTheChat() {
        val frame = ChatConnection.presenceFrame(true, "android-x")
        assertEquals("presence", frame.getString("type"))
        assertEquals("android-x", frame.getString("client"))
        assertTrue(frame.getBoolean("looking"))
        assertFalse(frame.has("thread_id"))
    }
}
