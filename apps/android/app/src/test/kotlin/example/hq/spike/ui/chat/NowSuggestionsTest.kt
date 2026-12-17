package example.hq.spike.ui.chat

import example.hq.spike.data.Offer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NowSuggestionsTest {
    private fun due(key: String = "due:t1") = NowSuggestion(key, "now_due", "Due today: Pay rent", "Help me pay rent")
    private val matter = NowSuggestion("matter:m:ab12", "now_matter", "Pick up: call Sarah", "Pick this up")
    private val idle = ChatUiState(connected = true, now = listOf(due()))

    @Test fun parseKeepsWellFormedSuggestionsAndAtMostTwo() {
        val body = """{"suggestions":[
            {"key":"due:t1","kind":"now_due","label":"Due today: Pay rent","prompt":"Help me","why":"x"},
            {"key":"","kind":"now_due","label":"No key","prompt":"p"},
            {"key":"waiting:w1","kind":"now_waiting","label":"2 things wait on you","prompt":"What waits"},
            {"key":"matter:m:1","kind":"now_matter","label":"Third","prompt":"p"}]}"""
        val got = NowSuggestions.parse(body)
        assertEquals(listOf("due:t1", "waiting:w1"), got.map { it.key })
    }

    @Test fun aBodyThatIsNotWhatHqSendsGivesNone() {
        assertTrue(NowSuggestions.parse("").isEmpty())
        assertTrue(NowSuggestions.parse("not json").isEmpty())
        assertTrue(NowSuggestions.parse("""{"suggestions":"no"}""").isEmpty())
        assertTrue(NowSuggestions.parse("{}").isEmpty())
    }

    @Test fun onlyAnOpenMatterCanBeMarkedDone() {
        assertTrue(NowSuggestions.canFinish(matter))
        assertFalse(NowSuggestions.canFinish(due()))
    }

    @Test fun withoutDropsOnlyThatSuggestion() {
        assertEquals(listOf(matter), NowSuggestions.without(listOf(due(), matter), "due:t1"))
    }

    @Test fun anIdleConnectedChatShowsWhatIsPending() {
        assertEquals(idle.now, NowSuggestions.forState(idle, hasApproval = false, hasProblemBar = false))
    }

    @Test fun nothingShowsWhenSomethingElseWantsAttentionOrThePersonIsBusy() {
        fun shown(s: ChatUiState, approval: Boolean = false, problem: Boolean = false) = NowSuggestions.forState(s, approval, problem).isNotEmpty()
        assertFalse(shown(idle.copy(connected = false)))
        assertFalse(shown(idle, approval = true))
        assertFalse(shown(idle, problem = true))
        assertFalse(shown(idle.copy(draft = "Remind me")))
        assertFalse(shown(idle.copy(live = LiveReply())))
        assertFalse(shown(idle.copy(failed = true)))
        assertFalse(shown(idle.copy(earlier = true)))
        assertFalse(shown(idle.copy(offerResult = OfferResult.NotNow)))
        assertFalse(shown(idle.copy(messages = listOf(UiMessage("r1", Speaker.Reply, "ok", offer = Offer("k", "line", "yes", true))))))
    }

    @Test fun aFinishedReplyHoldsThePillsForAQuietGapThenTheyShow() {
        val finished = 1_000_000L
        val held = idle.copy(nowShowAt = NowSuggestions.showAtAfterReply(finished))
        fun shownAt(at: Long) = NowSuggestions.forState(held, hasApproval = false, hasProblemBar = false, now = at).isNotEmpty()
        assertFalse(shownAt(finished))
        assertFalse(shownAt(finished + NowSuggestions.QUIET_GAP_MS - 1))
        assertTrue(shownAt(finished + NowSuggestions.QUIET_GAP_MS))
        // An app opened long after the last reply has nothing held.
        assertTrue(NowSuggestions.forState(idle, hasApproval = false, hasProblemBar = false, now = finished).isNotEmpty())
    }

    @Test fun theGapIsLongEnoughToReadAReplyButShortEnoughToStillBeAMention() {
        assertTrue(NowSuggestions.QUIET_GAP_MS in 5 * 60_000L..30 * 60_000L)
    }
}
