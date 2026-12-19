package example.hq.spike.ui.chat

import example.hq.spike.data.TeamInfo
import example.hq.spike.data.WatchedSession
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionsReducerTest {
    private fun session(id: String, status: String = "working", running: Boolean = true, wake: Boolean = false, label: String = "") =
        WatchedSession(id, label, "claude-code", status, running, wake, "T-1")

    private val two = SessionsUi(sessions = listOf(session("a"), session("b", status = "blocked")))

    @Test fun countsWatchedSessionsAndThoseWaitingOnAnAnswer() {
        assertEquals(2, two.count)
        assertEquals(1, two.waiting)
        assertEquals(0, SessionsUi().count)
    }

    @Test fun agentsThatEndedAreHistoryAndNeitherCountedNorListed() {
        val ended = (1..20).map { session("old$it", running = false, status = "done") }
        val ui = SessionsUi(sessions = ended + session("now"))
        assertEquals(1, ui.count)
        assertEquals(listOf("now"), ui.live.map { it.id })
        assertEquals(0, SessionsUi(sessions = ended).count)
        assertEquals(0, SessionsUi(sessions = ended).waiting)
    }

    @Test fun aWakeNotYetHandledCountsAsWaitingButOnlyWhileRunning() {
        val ui = SessionsUi(sessions = listOf(session("a", wake = true), session("b", wake = true, running = false)))
        assertEquals(1, ui.waiting)
    }

    @Test fun aRefreshReplacesTheListAndDropsBusyForARowThatIsGone() {
        val busy = SessionsReducer.stopRequested(two, "a")
        val out = SessionsReducer.loaded(busy, listOf(session("b")))
        assertEquals(listOf("b"), out.sessions.map { it.id })
        assertTrue(out.busy.isEmpty())
    }

    @Test fun theDetailsOfAHelperThatEndedCloseOnTheNextRefresh() {
        val open = two.copy(openId = "a")
        assertEquals("a", open.opened?.id)
        assertTrue(open.open)
        assertEquals("a", SessionsReducer.loaded(open, listOf(session("a"), session("b"))).openId)
        assertEquals(null, SessionsReducer.loaded(open, listOf(session("a", running = false), session("b"))).openId)
        assertEquals(null, SessionsReducer.loaded(open, listOf(session("b"))).openId)
        assertFalse(SessionsReducer.loaded(open, listOf(session("b"))).open)
    }

    @Test fun stoppingTheWatchedHelperClosesItsDetails() {
        val open = two.copy(openId = "a")
        assertEquals(null, SessionsReducer.stopped(SessionsReducer.stopRequested(open, "a"), "a").openId)
        assertEquals("a", SessionsReducer.stopped(SessionsReducer.stopRequested(open, "b"), "b").openId)
    }

    @Test fun stoppingWatchingRemovesTheRowAndAnEmptyListIsEmpty() {
        val out = SessionsReducer.stopped(SessionsReducer.stopped(SessionsReducer.stopRequested(two, "a"), "a"), "b")
        assertTrue(out.sessions.isEmpty())
        assertEquals(0, out.count)
        assertTrue(out.busy.isEmpty())
    }

    @Test fun aFailedStopKeepsTheRow() {
        val out = SessionsReducer.stopFailed(SessionsReducer.stopRequested(two, "a"), "a")
        assertEquals(2, out.count)
        assertTrue(out.busy.isEmpty())
    }

    @Test fun theNameFallsBackFromLabelToHarnessToAPlainWord() {
        assertEquals("Build", SessionsReducer.name(session("a", label = "Build"), "Agent"))
        assertEquals("claude-code", SessionsReducer.name(session("a"), "Agent"))
        assertEquals("Agent", SessionsReducer.name(session("a").copy(harness = ""), "Agent"))
    }
    private fun team(id: String, state: String = "working", live: Int = 2) =
        TeamInfo(id, "Audit the vault", state, live, 0, live, emptyList(), false)

    @Test fun onlyTeamsWithAHelperAtWorkGetACircle() {
        val ui = SessionsUi(teams = listOf(team("a"), team("b", state = "settled", live = 0), team("c", state = "quiet", live = 0)))
        assertEquals(listOf("a"), ui.workingTeams.map { it.id })
    }

    @Test fun aTeamSheetOpensOnlyForATeamThatIsThere() {
        val ui = SessionsUi(teams = listOf(team("a")))
        assertEquals("a", SessionsReducer.teamOpened(ui, "a").openedTeam?.id)
        assertEquals(null, SessionsReducer.teamOpened(ui, "missing").openTeamId)
        assertEquals(null, SessionsReducer.teamClosed(SessionsReducer.teamOpened(ui, "a")).openTeamId)
    }

    @Test fun aRefreshThatNoLongerHasTheTeamClosesItsSheetAndDropsItsStopMark() {
        val ui = SessionsReducer.teamStopRequested(SessionsReducer.teamOpened(SessionsUi(teams = listOf(team("a"), team("b"))), "a"), "a")
        assertEquals(setOf("a"), ui.stoppingTeams)
        val out = SessionsReducer.teamsLoaded(ui, listOf(team("b")))
        assertEquals(null, out.openTeamId)
        assertTrue(out.stoppingTeams.isEmpty())
        assertEquals(listOf("b"), out.teams.map { it.id })
    }

    @Test fun aSecondStopWhileOneRunsIsIgnoredAndTheMarkClearsWhenItEnds() {
        val ui = SessionsUi(teams = listOf(team("a")))
        val once = SessionsReducer.teamStopRequested(ui, "a")
        assertEquals(once, SessionsReducer.teamStopRequested(once, "a"))
        assertTrue(SessionsReducer.teamStopDone(once, "a").stoppingTeams.isEmpty())
        assertEquals(ui, SessionsReducer.teamStopRequested(ui, "missing"))
    }
}
