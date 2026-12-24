package example.hq.spike.ui.chat

import example.hq.spike.data.ChatConnection
import example.hq.spike.data.ChatEvent
import example.hq.spike.data.TopicRef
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
        assertEquals(null, plain.topic)
        val named = ChatEvent.parse("""{"type":"reply_notice","thread_id":"th-1","count":1,"topic":{"id":"tp-1","tag":"shop","name":"Shop website"}}""") as ChatEvent.ReplyNotice
        assertEquals("Shop website", named.topic?.name)
    }

    @Test
    fun aTapOpensTheTopicThatWasAnswered() {
        assertEquals("hq://topics/tp-1", noticeLink(TopicRef("tp-1", "shop", "Shop website"), "th-1"))
        assertEquals("hq://chat/main-1", noticeLink(null, "main-1"))
        assertEquals("hq://chat", noticeLink(null, null))
    }

    @Test
    fun aTopicsNoticeStaysUntilThatTopicIsOnScreen() {
        assertFalse(noticeAnswered(about = "th-1", shown = "main"))
        assertTrue(noticeAnswered(about = "th-1", shown = "th-1"))
        assertTrue(noticeAnswered(about = null, shown = "main"))
        assertFalse(noticeAnswered(about = null, shown = null))
    }

    @Test
    fun aFinishedTurnAloneNoLongerNotifies() {
        // The phone alerts only on the server's decision, never on every turn_end it hears.
        assertNotNull(ChatEvent.parse("""{"type":"turn_end","thread_id":"t1","message_id":"m1","for_owner":false}"""))
    }

    @Test
    fun presenceNamesTheDeviceAndTheChatOnScreen() {
        val frame = ChatConnection.presenceFrame("th-1", "android-x")
        assertEquals("presence", frame.getString("type"))
        assertEquals("android-x", frame.getString("client"))
        assertTrue(frame.getBoolean("looking"))
        assertEquals("th-1", frame.getJSONArray("chats").getString(0))
        val away = ChatConnection.presenceFrame(null, "android-x")
        assertFalse(away.getBoolean("looking"))
        assertEquals(0, away.getJSONArray("chats").length())
    }

    @Test
    fun aReplyNoticeCarriesTheRepliesWordsWithoutMarkdown() {
        val text = replyNoticeText("## Plan\n\nI **moved** the meeting to `Friday`. See [the note](hq://n/1) for why.\n\nNothing else changed.")!!
        assertFalse(text.line.contains("**"))
        assertFalse(text.line.contains("`"))
        assertFalse(text.line.contains("]("))
        assertTrue(text.line.contains("moved the meeting to Friday"))
        assertTrue(text.expanded.contains("Nothing else changed."))
    }

    @Test
    fun aLongReplyIsTrimmedOnAWordForTheLineAndTheExpandedText() {
        val long = (1..400).joinToString(" ") { "word$it" }
        val text = replyNoticeText(long)!!
        assertTrue(text.line.length <= 201)
        assertTrue(text.line.endsWith("…"))
        assertFalse(text.line.dropLast(1).endsWith("wor"))
        assertTrue(text.expanded.length in text.line.length..701)
    }

    @Test
    fun aReplyWithNothingToShowKeepsTheGeneralWords() {
        assertEquals(null, replyNoticeText(null))
        assertEquals(null, replyNoticeText("   \n "))
    }

    /** The notice is on the lock screen and a paired watch, so a key HQ was asked for is read in the app. */
    @Test
    fun aReplyThatHoldsAKeyKeepsTheGeneralWords() {
        val key = "sk-" + "ant-" + "a1B2c3D4".repeat(6)
        assertEquals(null, replyNoticeText("Here is the key you asked for: $key"))
        assertNotNull(replyNoticeText("Here is the key you asked for. Open HQ to read it."))
    }
}
