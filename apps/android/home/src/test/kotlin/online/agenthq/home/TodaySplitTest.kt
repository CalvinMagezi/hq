package online.agenthq.home

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** A wide screen shows Today in two columns, and nothing may be in both or in neither. */
class TodaySplitTest {
    private val rows = TodayWidgetRows(
        approvalCount = 2,
        approvals = listOf(ApprovalWidgetRow("a", "Helper", "Asks to run a check")),
        approvalFailed = true,
        asks = listOf(AskWidgetRow("q", "Which day?", "1", emptyList())),
        helpers = listOf(HelperWidgetRow("h", "Helper", null, AgentState.WORKING, null, null)),
        taskLine = TaskWidgetRow(1, "Tidy"),
        vault = listOf(VaultWidgetRow("Notebooks/A.md", "A", "Notebooks", 1)),
        calendar = listOf(CalendarWidgetRow(1, false, "Review")),
    )

    @Test
    fun theTwoColumnsHoldEverythingOnce() {
        val needs = rows.onlyNeeds()
        val rest = rows.withoutNeeds()
        assertEquals(
            rows,
            rest.copy(approvalCount = needs.approvalCount, approvals = needs.approvals, approvalFailed = needs.approvalFailed, asks = needs.asks),
        )
        assertEquals(TodayWidgetRows(), needs.withoutNeeds())
        assertEquals(TodayWidgetRows(), rest.onlyNeeds())
    }

    @Test
    fun withNothingBesideThemTheNeedsKeepTheWholeWidth() {
        assertFalse(rows.onlyNeeds().withoutNeeds().hasContent)
        assertTrue(rows.withoutNeeds().hasContent)
    }
}
