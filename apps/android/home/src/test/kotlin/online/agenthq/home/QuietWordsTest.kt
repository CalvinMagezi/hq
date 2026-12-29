package online.agenthq.home

import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithText
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner

/** What home says when there is little or nothing to say. */
@RunWith(RobolectricTestRunner::class)
class QuietWordsTest {
    @get:Rule val compose = createEmptyComposeRule()

    private fun show(content: @Composable () -> Unit, check: () -> Unit) {
        Robolectric.buildActivity(ComponentActivity::class.java).use {
            it.setup().get().setContent(content = content)
            compose.waitForIdle()
            check()
        }
    }

    private fun widgets(rows: TodayWidgetRows, noAnswer: Boolean): @Composable () -> Unit = {
        TodayWidgetGroup(rows, null, noAnswer, 0L, { _, _ -> }, { _, _ -> }, {}, {}, {}, {}, {}, {})
    }

    @Test fun aQuietStripSaysNothingNeedsYou() = show({ HqStrip(HqState(approvals = 0, agents = emptyList(), updatedAt = 0L), locked = true, openHq = null) }) {
        compose.onNodeWithText("Nothing needs you").assertExists()
        compose.onNodeWithText("Working (0), idle (0), waiting (0)").assertDoesNotExist()
    }

    private val ask = AskWidgetRow("n1", "Start the next one?", null, emptyList())

    @Test fun aQuestionAloneShowsNoApprovalsCardAndKeepsItsTrouble() =
        show(widgets(TodayWidgetRows(asks = listOf(ask)), noAnswer = true)) {
            compose.onNodeWithText("Approvals").assertDoesNotExist()
            compose.onNodeWithText("No answer from HQ yet. You can try again.").assertExists()
        }

    @Test fun listedApprovalsAreNotCountedAgainAndTheRestAre() =
        show(widgets(TodayWidgetRows(approvalCount = 3, approvals = listOf(ApprovalWidgetRow("v1", "HQ", "Run a command"))), noAnswer = false)) {
            compose.onNodeWithText("3 approvals pending").assertDoesNotExist()
            compose.onNodeWithText("2 more in HQ").assertExists()
        }
}
