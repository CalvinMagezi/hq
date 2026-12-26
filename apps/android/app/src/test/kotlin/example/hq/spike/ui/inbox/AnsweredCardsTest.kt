package example.hq.spike.ui.inbox

import example.hq.spike.data.InboxCache
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

/** A card leaves with the tap and comes back if HQ refuses; the last waiting list is there the next time the app opens. */
@RunWith(RobolectricTestRunner::class)
class AnsweredCardsTest {
    private fun card(id: String) = InboxCard(id, CardKind.Approval, "Save a commit", "", "HQ", "2026-12-19T10:00:00Z", CardIcon.Sparkle, null, true, "Allow", null, "HQ", "pending")

    private val needs = listOf(card("a"), card("b"), card("c"))

    @Test fun aRefusedAnswerPutsTheCardBackWhereItWas() {
        val answered = AnsweredCards()
        val left = answered.take(needs, needs[1])
        assertEquals(listOf("a", "c"), left.map { it.id })
        assertEquals(setOf("b"), answered.ids)
        assertEquals(listOf("a", "b", "c"), answered.putBack(left, needs[1])?.map { it.id })
        assertEquals(emptySet<String>(), answered.ids)
    }

    @Test fun aSettledAnswerNoLongerHidesAnything() {
        val answered = AnsweredCards()
        val left = answered.take(needs, needs[0])
        answered.done(needs[0])
        assertEquals(emptySet<String>(), answered.ids)
        assertNull(answered.putBack(left, needs[0]))
    }

    @Test fun theLastWaitingListIsReadBack() {
        val c = RuntimeEnvironment.getApplication()
        assertNull(InboxCache.load(c))
        InboxCache.save(c, """{"notifications":[{"id":"n1","kind":"action_needed","title":"Save a commit","state":"pending","created_at":"2026-12-19T10:00:00Z"}],"needs_you_owner_only":1}""")
        val kept = InboxCache.load(c)!!
        assertEquals(listOf("n1"), kept.items.map { it.id })
        assertEquals(1, kept.needsOwnerOnly)
        InboxCache.save(c, "not json")
        assertNull(InboxCache.load(c))
    }
}
