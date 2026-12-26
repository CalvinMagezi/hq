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
        assertEquals(listOf("Café noir", "My-Café", "Acafé", "Scafé"), rankApps(labels, " CAFE ") { SearchLabel(it) })
    }

    @Test fun laterWordPrefixOutranksEarlierSubstring() {
        val labels = listOf("Scafé", "Scafé Café")
        assertEquals(labels.reversed(), rankApps(labels, "cafe") { SearchLabel(it) })
    }

    @Test fun emptySpaceOnlyAndUnmatchedQueriesReturnNoApps() {
        val labels = listOf("Calendar")
        for (query in listOf("", "   ", "missing")) {
            assertTrue(rankApps(labels, query) { SearchLabel(it) }.isEmpty())
        }
    }

    @Test fun digitsMatchWithWordBoundaries() {
        val labels = listOf("A12", "App 2", "App2")
        assertEquals(listOf("App 2", "A12", "App2"), rankApps(labels, "2") { SearchLabel(it) })
    }

    @Test fun returnsAtMostEightApps() {
        val labels = ('A'..'L').map { "App $it" }
        assertEquals(labels.take(8), rankApps(labels, "app") { SearchLabel(it) })
    }

    @Test fun theLikelierAppComesFirstAmongEqualMatches() {
        val labels = listOf("Calculator", "Calendar", "Camera")
        val order = mapOf("Camera" to 0, "Calendar" to 1)
        val ranked = rankApps(labels, "ca", { order[it] ?: Int.MAX_VALUE }) { SearchLabel(it) }
        assertEquals(listOf("Camera", "Calendar", "Calculator"), ranked)
    }

    @Test fun useNeverLiftsAMatchInsideAWordOverAWordStart() {
        val labels = listOf("Podcasts", "Castbox")
        val ranked = rankApps(labels, "cast", { if (it == "Podcasts") 0 else 1 }) { SearchLabel(it) }
        assertEquals(listOf("Castbox", "Podcasts"), ranked)
    }

    @Test fun initialsFindAppsByWordsAndCapitals() {
        val labels = listOf("Google Maps", "WhatsApp", "YouTube", "Gmail")
        assertEquals(listOf("Google Maps", "Gmail"), rankApps(labels, "gm") { SearchLabel(it) })
        assertEquals("WhatsApp", rankApps(labels, "wa") { SearchLabel(it) }.first())
        assertEquals("YouTube", rankApps(labels, "yt") { SearchLabel(it) }.first())
    }

    @Test fun oneSlipStillFindsTheApp() {
        val labels = listOf("Chrome", "Calendar", "Spotify", "WhatsApp")
        for (slip in listOf("chrme", "chromr", "chrmoe", "chromee")) {
            assertEquals(slip, listOf("Chrome"), rankApps(labels, slip) { SearchLabel(it) })
        }
        assertEquals(listOf("Calendar"), rankApps(labels, "calnd") { SearchLabel(it) })
        assertTrue(rankApps(labels, "chmre") { SearchLabel(it) }.isEmpty())
        assertTrue(rankApps(labels, "xpt") { SearchLabel(it) }.isEmpty())
    }

    @Test fun slipsAreOnlyARescueWhenNothingMatchesAsTyped() {
        val labels = listOf("Mail", "Main menu")
        assertEquals(listOf("Mail"), rankApps(labels, "mail") { SearchLabel(it) })
    }

    @Test fun notesAndEventsAreFoundByAnyWordOrderAndHiddenWhenLocked() {
        val phone = state.copy(
            recentNotes = listOf(
                HqRecentNote("Notebooks/Projects/Phone theme plan.md", "", "Projects", 2),
                HqRecentNote("Notebooks/Inbox/Groceries.md", "Groceries", "Inbox", 1),
            ),
            calendarEvents = listOf(
                HqCalendarEvent(2_000, 3_000, false, "Plan review"),
                HqCalendarEvent(1_000, 1_500, false, "Phone plan"),
            ),
        )
        assertEquals(listOf("Phone theme plan"), noteSearchRows(phone, false, "plan phone").map(::noteTitle))
        assertEquals(listOf("Phone plan", "Plan review"), eventSearchRows(phone, false, "plan", 0).map { it.title })
        assertEquals("an ended event is not found", listOf("Plan review"), eventSearchRows(phone, false, "plan", 1_600).map { it.title })
        assertTrue(noteSearchRows(phone, true, "plan").isEmpty())
        assertTrue(eventSearchRows(phone, true, "plan", 0).isEmpty())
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
