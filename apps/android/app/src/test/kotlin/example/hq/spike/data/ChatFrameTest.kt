package example.hq.spike.data

import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class ChatFrameTest {
    @Test fun frameCarriesThePhoneZoneAndClock() {
        val f = ChatConnection.chatFrame("hi", "t1", "c1", null, emptyList(), null, zone = "Europe/London", nowUtc = Instant.parse("2026-11-10T12:00:00Z"))
        assertEquals("chat", f.getString("type"))
        assertEquals("Europe/London", f.getJSONObject("device").getString("tz"))
        assertEquals("2026-11-10T12:00:00Z", f.getJSONObject("device").getString("now_utc"))
        assertEquals("hi", f.getString("content"))
        assertEquals("android", f.getString("via"))
    }

    @Test fun optionalFieldsStayOptional() {
        val f = ChatConnection.chatFrame("hi", null, "c1", null, emptyList(), null)
        assertFalse(f.has("replace_from") || f.has("source"))
        assertEquals(true, f.isNull("thread_id"))
        assertEquals(true, f.has("device"))
    }

    @Test fun marksGoOnlyWhenSet() {
        val plain = ChatConnection.chatFrame("hi", "t1", "c1", null, emptyList(), null)
        assertFalse(plain.has("reply_to") || plain.has("off_record"))
        val marked = ChatConnection.chatFrame("hi", "t1", "c1", null, emptyList(), null, marks = SendMarks(replyTo = "m9", offRecord = true))
        assertEquals("m9", marked.getString("reply_to"))
        assertEquals(true, marked.getBoolean("off_record"))
    }

    @Test fun topicAndConfirmGoOnlyWhenSet() {
        val plain = ChatConnection.chatFrame("hi", "t1", "c1", null, emptyList(), null)
        assertFalse(plain.has("topic") || plain.has("confirm_drop"))
        val inTopic = ChatConnection.chatFrame("hi", "t1", "c1", null, emptyList(), null, marks = SendMarks(topic = "rent", confirmDrop = true))
        assertEquals("rent", inTopic.getString("topic"))
        assertEquals(true, inTopic.getBoolean("confirm_drop"))
    }

    @Test fun theSharedMarkGoesOnlyForAnotherAppsContentAndNamesItsApp() {
        val plain = ChatConnection.chatFrame("hi", "t1", "c1", null, emptyList(), null)
        assertFalse(plain.has("shared"))
        val named = ChatConnection.chatFrame("hi", "t1", "c1", null, emptyList(), null, shared = "Chrome")
        assertEquals("Chrome", named.getJSONObject("shared").getString("app"))
        // An app that could not be named still marks the message; it just names no one.
        val unnamed = ChatConnection.chatFrame("hi", "t1", "c1", null, emptyList(), null, shared = "")
        assertEquals(true, unnamed.has("shared"))
        assertFalse(unnamed.getJSONObject("shared").has("app"))
    }

    @Test fun screenTextGoesOnlyWhenSharedAndNamesItsApp() {
        val plain = ChatConnection.chatFrame("hi", "t1", "c1", null, emptyList(), "voice")
        assertFalse(plain.has("screen"))
        val shared = ChatConnection.chatFrame("hi", "t1", "c1", null, emptyList(), "voice", screen = ScreenShare("Chrome", "page words"))
        assertEquals("Chrome", shared.getJSONObject("screen").getString("app"))
        assertEquals("page words", shared.getJSONObject("screen").getString("text"))
        // The words ride beside the question, never inside it.
        assertEquals("hi", shared.getString("content"))
    }

    @Test fun aPictureOfTheScreenRidesAsTheFirstAttachmentAndSaysSo() {
        val pic = example.hq.spike.ui.chat.blocks.Attachment("screen-1.jpg", "_media/web/2026-12-06/screen-1.jpg", "image/jpeg", 90_000)
        val frame = ChatConnection.chatFrame("hi", "t1", "c1", null, emptyList(), "voice", screen = ScreenShare("YouTube", picture = pic))
        val screen = frame.getJSONObject("screen")
        assertEquals("YouTube", screen.getString("app"))
        assertEquals(true, screen.getBoolean("picture"))
        assertFalse("no words were shared, so no text key", screen.has("text"))
        assertEquals("_media/web/2026-12-06/screen-1.jpg", frame.getJSONArray("attachments").getJSONObject(0).getString("path"))
        val plain = ChatConnection.chatFrame("hi", "t1", "c1", null, emptyList(), "voice", screen = ScreenShare("Chrome", "page words"))
        assertFalse(plain.getJSONObject("screen").has("picture"))
        assertEquals(0, plain.getJSONArray("attachments").length())
    }

    @Test fun storedMarksAreRead() {
        val m = StoredMessage.from(org.json.JSONObject("""{"message_id":"m1","role":"user","content":"x","reply_to":"m0","starred_at":"2026-12-02T10:00:00Z","off_record":true}"""))
        assertEquals("m0", m.replyTo)
        assertEquals("2026-12-02T10:00:00Z", m.starredAt)
        assertEquals(true, m.offRecord)
        val old = StoredMessage.from(org.json.JSONObject("""{"message_id":"m1","role":"user","content":"x","reply_to":null}"""))
        assertEquals(null, old.replyTo)
        assertEquals(false, old.offRecord)
    }
}
