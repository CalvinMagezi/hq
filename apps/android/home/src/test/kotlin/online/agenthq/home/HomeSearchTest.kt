package online.agenthq.home

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeSearchTest {
    @Test fun normalizesCaseAndBothFormsOfAccents() {
        assertEquals("ecole 2", normalizeSearch("ÉCOLE 2"))
        assertEquals("ecole 2", normalizeSearch("E\u0301cole 2"))
    }

    @Test fun wordPrefixesFirstThenDrawerLabelOrder() {
        val labels = listOf("Acafé", "Café noir", "My-Café", "Scafé")
        assertEquals(listOf("Café noir", "My-Café", "Acafé", "Scafé"), rankApps(labels, " CAFE ") { it })
    }

    @Test fun laterWordPrefixOutranksEarlierSubstring() {
        val labels = listOf("Scafé", "Scafé Café")
        assertEquals(labels.reversed(), rankApps(labels, "cafe") { it })
    }

    @Test fun emptySpaceOnlyAndUnmatchedQueriesReturnNoApps() {
        val labels = listOf("Calendar")
        for (query in listOf("", "   ", "missing")) {
            assertTrue(rankApps(labels, query) { it }.isEmpty())
        }
    }

    @Test fun digitsMatchWithWordBoundaries() {
        val labels = listOf("A12", "App 2", "App2")
        assertEquals(listOf("App 2", "A12", "App2"), rankApps(labels, "2") { it })
    }

    @Test fun returnsAtMostEightApps() {
        val labels = ('A'..'L').map { "App $it" }
        assertEquals(labels.take(8), rankApps(labels, "app") { it })
    }

    @Test fun lockedHidesAllHqRows() {
        assertTrue(hqSearchRows(state, locked = true, query = "review").isEmpty())
    }

    @Test fun hqRowsMatchNamesAndTitlesAndKeepLongTitlesWhole() {
        assertEquals(
            listOf(
                HqSearchRow("Reviewer", HqDestination.CHAT, longTitle, AgentState.WORKING),
                HqSearchRow("Other", HqDestination.CHAT, longTitle, AgentState.WAITING),
                HqSearchRow(longTitle, HqDestination.TASKS),
                HqSearchRow("Review approval", HqDestination.INBOX),
            ),
            hqSearchRows(state, locked = false, query = "réview"),
        )
    }

    @Test fun nullTitlesAreSkippedWithoutDroppingNamedAgent() {
        val noTitles = state.copy(
            agents = listOf(HqAgent(AgentState.IDLE, "Reviewer", null), HqAgent(AgentState.IDLE, null, null)),
            activeTaskTitle = null,
            newestApprovalTitle = null,
        )
        assertEquals(
            listOf(HqSearchRow("Reviewer", HqDestination.CHAT, agentState = AgentState.IDLE)),
            hqSearchRows(noTitles, locked = false, query = "review"),
        )
    }

    private val longTitle = "Review " + "a long title ".repeat(30)
    private val state = HqState(
        approvals = 1,
        agents = listOf(
            HqAgent(AgentState.WORKING, "Reviewer", longTitle),
            HqAgent(AgentState.WAITING, "Other", longTitle),
            HqAgent(AgentState.IDLE, "Unmatched", null),
        ),
        updatedAt = 1,
        activeTaskTitle = longTitle,
        newestApprovalTitle = "Review approval",
    )
}
