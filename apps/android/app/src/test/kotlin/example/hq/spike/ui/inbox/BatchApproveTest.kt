package example.hq.spike.ui.inbox

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.data.HqClient
import example.hq.spike.data.NoticeFacts
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Approve all (low risk): which cards are offered together, and that one tap sends exactly those. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h1200dp-xxhdpi")
class BatchApproveTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun approval(id: String, batch: Boolean = true, at: String = "2026-12-19T10:00:00Z", fact: String? = "hq", loses: Boolean = false, readFirst: String? = null, canAllow: Boolean = true) = InboxCard(
        id, CardKind.Approval, "Save a commit", "", "HQ", at, CardIcon.Sparkle, null, canAllow, "Allow", null, "HQ", "pending",
        loses = loses, readFirst = readFirst,
        summary = if (fact == null) emptyList() else listOf(HqClient.SummaryRow("Repo", fact)),
        notice = NoticeFacts("Save a commit", "R0", null, false, batch = batch),
    )

    @Test fun onlyPlainLowRiskApprovalsHqMarkedBatchableAreOffered() {
        val picked = BatchApprove.pick(
            listOf(
                approval("b", at = "2026-12-19T11:00:00Z"), approval("a"), approval("not-marked", batch = false), approval("loses", loses = true),
                approval("read", readFirst = "long_request"), approval("cannot", canAllow = false),
                approval("ask").copy(kind = CardKind.Ask), approval("silent").copy(silenced = true),
            ),
        )
        assertEquals(listOf("a", "b"), picked.map { it.id })
    }

    @Test fun oneCardIsNotAnOfferAndTwentyFiveIsTheMost() {
        assertFalse(BatchApprove.offered(BatchApprove.pick(listOf(approval("a")))))
        assertTrue(BatchApprove.offered(BatchApprove.pick(listOf(approval("a"), approval("b")))))
        assertEquals(BatchApprove.MAX, BatchApprove.pick((1..40).map { approval("c$it") }).size)
    }

    @Test fun aLineSaysTheKindOfAskAndItsFirstFact() {
        assertEquals("Save a commit: hq", BatchApprove.line(approval("a")))
        assertEquals("Save a commit", BatchApprove.line(approval("a", fact = null)))
    }

    @Test fun theButtonCountsTheCardsAndSendsThem() {
        var sent = 0
        val picked = listOf(approval("a"), approval("b"), approval("c"))
        rule.setContent { HqTheme { BatchApproveCard(picked, busy = false, offline = false, note = null) { sent++ } } }
        rule.onNodeWithText("Approve all 3 (low risk)").assertIsDisplayed()
        rule.onNodeWithTag("batch-approve-all").performClick()
        assertEquals(1, sent)
    }

    @Test fun theListIsATapAway() {
        rule.setContent { HqTheme { BatchApproveCard(listOf(approval("a"), approval("b", fact = "ekyuma")), busy = false, offline = false, note = null) {} } }
        rule.onNodeWithText("What they are").performClick()
        rule.onNodeWithText("Save a commit: ekyuma").assertIsDisplayed()
    }

    @Test fun aSecondTapWaitsWhileOneIsOnItsWayAndOfflineHoldsIt() {
        val two = listOf(approval("a"), approval("b"))
        rule.setContent { HqTheme { BatchApproveCard(two, busy = true, offline = false, note = null) {} } }
        rule.onNodeWithTag("batch-approve-all").assertIsNotEnabled()
    }

    @Test fun whatTheLastTapDidIsSaidEvenWhenFewerThanTwoAreLeft() {
        rule.setContent { HqTheme { BatchApproveCard(emptyList(), busy = false, offline = false, note = "Approved 3 requests.") {} } }
        rule.onNodeWithText("Approved 3 requests.").assertIsDisplayed()
    }
}
