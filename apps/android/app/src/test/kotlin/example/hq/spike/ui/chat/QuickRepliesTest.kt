package example.hq.spike.ui.chat

import example.hq.spike.data.QuickKind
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

    private fun offering(kind: QuickKind) =
        UiMessage.saved("c1", Speaker.Reply, "Two things are left.", createdAt = at, quickReplies = listOf("Get the preview", "Send a helper"), quickKind = kind)
    private fun said(id: String, text: String, replyTo: String? = null) = UiMessage.saved(id, Speaker.User, text, marks = Marks(replyTo = replyTo))

    @Test fun stepsAreTickedOffOneByOneWhetherTheTapWentAtOnceOrWaitedInLine() {
        val c = offering(QuickKind.Steps)
        val one = listOf(c, said("u1", "Get the preview", "c1"), said("u2", "something of my own"))
        assertEquals(QuickReplies.State.Open(listOf("Send a helper"), done = listOf("Get the preview")), QuickReplies.stateOf(one, c, now))
        assertEquals(QuickReplies.State.Open(emptyList(), done = c.quickReplies), QuickReplies.stateOf(one + said("u3", "Send a helper"), c, now))
        // The same words sent before the card, or as the answer to another one, tick nothing.
        val elsewhere = listOf(said("u0", "Send a helper"), c, said("u1", "Send a helper", "other"))
        assertEquals(QuickReplies.State.Open(c.quickReplies), QuickReplies.stateOf(elsewhere, c, now))
        // A day later what was not tapped is no longer offered.
        assertEquals(QuickReplies.State.Open(emptyList(), done = listOf("Get the preview")), QuickReplies.stateOf(one, c, now + QuickReplies.MAX_AGE_MS))
        assertNull(QuickReplies.stateOf(listOf(c), c, now + QuickReplies.MAX_AGE_MS))
        assertTrue(QuickReplies.asking(listOf(c), now))
    }

    @Test fun whatToSayNextIsOfferedOnlyUntilTheOwnerSaysSomethingAndHoldsNothingElseBack() {
        val c = offering(QuickKind.Next)
        assertEquals(QuickReplies.State.Open(c.quickReplies, next = true), QuickReplies.stateOf(listOf(said("u0", "hi"), c), c, now))
        assertEquals(false, QuickReplies.asking(listOf(c), now))
        assertNull(QuickReplies.stateOf(listOf(c, said("u1", "thanks")), c, now))
    }

    @Test fun aCardFromBeforeTheKindIsAQuestion() {
        assertEquals(listOf(QuickKind.Steps, QuickKind.Next, QuickKind.Ask, QuickKind.Ask), listOf("steps", "next", "ask", null).map(QuickKind::from))
    }

    @Test fun aStaleCardOrOneWithoutOptionsShowsNothing() {
        val c = card()
        assertNull(QuickReplies.stateOf(listOf(c), c, now + QuickReplies.MAX_AGE_MS))
        val plain = card(emptyList())
        assertNull(QuickReplies.stateOf(listOf(plain), plain, now))
    }
}
