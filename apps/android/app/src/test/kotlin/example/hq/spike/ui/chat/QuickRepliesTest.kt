package example.hq.spike.ui.chat

import example.hq.spike.data.StoredMessage
import example.hq.spike.data.quickRepliesFrom
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.time.Instant

class QuickRepliesTest {
    private val at = "2026-12-04T10:00:00+00:00"
    private val now = Instant.parse("2026-12-04T10:01:00Z").toEpochMilli()
    private fun card(replies: List<String> = listOf("Yes, restart it", "No, leave it")) =
        UiMessage.saved("c1", Speaker.Reply, "Needs you: restart it?", createdAt = at, quickReplies = replies)

    @Test fun onlyShortNonEmptyStringsAreKeptAtMostThree() {
        val raw = JSONArray(listOf("A", " ", "B", "C", "D")).put(7)
        assertEquals(listOf("A", "B", "C"), quickRepliesFrom(raw))
        assertTrue(quickRepliesFrom(null).isEmpty())
        assertTrue(quickRepliesFrom(JSONArray(listOf("x".repeat(81)))).isEmpty())
    }

    @Test fun aSavedCardCarriesItsOptions() {
        val stored = StoredMessage.from(
            org.json.JSONObject("""{"message_id":"c1","thread_id":"t","role":"assistant","content":"Restart?","created_at":"$at","meta":{"quick_replies":["Yes","No"]}}"""),
        )
        assertEquals(listOf("Yes", "No"), stored.quickReplies)
    }

    @Test fun anUnansweredRecentCardOffersItsButtons() {
        val c = card()
        assertEquals(QuickReplies.State.Open(listOf("Yes, restart it", "No, leave it")), QuickReplies.stateOf(listOf(c), c, now))
    }

    @Test fun aLaterMessageThatRepliesToTheCardAnswersIt() {
        val c = card()
        val tapped = UiMessage.saved("u1", Speaker.User, "No, leave it", marks = Marks(replyTo = "c1"))
        assertEquals(QuickReplies.State.Answered("No, leave it"), QuickReplies.stateOf(listOf(c, tapped), c, now))
        val other = UiMessage.saved("u2", Speaker.User, "Yes", marks = Marks(replyTo = "elsewhere"))
        assertTrue(QuickReplies.stateOf(listOf(c, other), c, now) is QuickReplies.State.Open)
    }

    @Test fun theChatIsAskingOnlyWhileTheNewestMessageIsAnUnansweredCard() {
        val c = card()
        assertTrue(QuickReplies.asking(listOf(c), now))
        val tapped = UiMessage.saved("u1", Speaker.User, "No, leave it", marks = Marks(replyTo = "c1"))
        assertEquals(false, QuickReplies.asking(listOf(c, tapped), now))
        val plain = UiMessage.saved("p1", Speaker.Reply, "Done.", createdAt = at)
        assertEquals(false, QuickReplies.asking(listOf(c, plain), now))
        assertEquals(false, QuickReplies.asking(emptyList(), now))
        assertEquals(false, QuickReplies.asking(listOf(c), now + QuickReplies.MAX_AGE_MS))
    }

    @Test fun aStaleCardOrOneWithoutOptionsShowsNothing() {
        val c = card()
        assertNull(QuickReplies.stateOf(listOf(c), c, now + QuickReplies.MAX_AGE_MS))
        val plain = card(emptyList())
        assertNull(QuickReplies.stateOf(listOf(plain), plain, now))
    }
}
