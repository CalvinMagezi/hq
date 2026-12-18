package online.agenthq.home

import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TodayRowsTest {
    private val now = 1_800_000_000_000L
    private val longTitle = "Long title ".repeat(100)
    private val state = HqState(
        approvals = 2,
        agents = listOf(
            HqAgent(AgentState.WORKING, "Agent", longTitle),
            HqAgent(AgentState.WAITING, "Another agent", null),
            HqAgent(AgentState.IDLE, null, null),
        ),
        updatedAt = now,
        activeTaskTitle = longTitle,
        newestApprovalTitle = longTitle,
        tasksRunning = 3,
    )

    @Test fun lockedReturnsOnlyCounts() {
        val digest = DigestState.Rows(listOf(DigestGroup("Private app", listOf(longTitle))))
        assertEquals(
            TodayRows.Panels(2, null, AgentCounts(1, 1, 1), emptyList(), 3, null, DigestPanelRows.Total(1)),
            todayRows(state, digest, locked = true, now),
        )
    }

    @Test fun unlockedKeepsLongTitlesAndSkipsMissingTitles() {
        assertEquals(
            TodayRows.Panels(
                2, longTitle, AgentCounts(1, 1, 1),
                listOf(
                    AgentPanelRow(AgentState.WORKING, "Agent", longTitle),
                    AgentPanelRow(AgentState.WAITING, "Another agent", null),
                    AgentPanelRow(AgentState.IDLE, null, null),
                ),
                3, longTitle, null,
            ),
            todayRows(state, DigestState.Unavailable, locked = false, now),
        )
        val missing = state.copy(newestApprovalTitle = null, activeTaskTitle = null)
        val rows = todayRows(missing, DigestState.Unavailable, locked = false, now) as TodayRows.Panels
        assertNull(rows.newestApprovalTitle)
        assertNull(rows.activeTaskTitle)
    }

    @Test fun staleOrMissingReturnsOnlyUnreachable() {
        val digest = DigestState.Counts(listOf(AppCount("App", 2)))
        val boundary = state.copy(updatedAt = now - TEN_MINUTES_MS)
        val stale = boundary.copy(updatedAt = boundary.updatedAt - 1)
        assertEquals(TodayRows.Unreachable, todayRows(null, digest, locked = false, now))
        assertEquals(TodayRows.Unreachable, todayRows(stale, digest, locked = false, now))
        assertEquals(todayRows(state, digest, locked = false, now), todayRows(boundary, digest, locked = false, now))
    }

    @Test fun digestMapsAllSourceStates() = runBlocking {
        val counts = listOf(AppCount("App", 3), AppCount("Other", 2))
        val groups = listOf(DigestGroup("App", listOf(longTitle)))
        val source = FakeDigestSource(DigestState.Rows(groups))
        assertNull(digestPanelRows(NoDigestSource.rows.first(), locked = false))
        assertEquals(DigestPanelRows.Counts(counts), digestPanelRows(DigestState.Counts(counts), locked = false))
        assertEquals(DigestPanelRows.Total(5), digestPanelRows(DigestState.Counts(counts), locked = true))
        assertEquals(DigestPanelRows.Groups(groups), digestPanelRows(source.rows.first(), locked = false))
        assertEquals(DigestPanelRows.Total(1), digestPanelRows(source.rows.first(), locked = true))
    }

    @Test fun actingChipOnlyExposesStopWhenActive() = runBlocking {
        var stops = 0
        val stop = { stops++; Unit }
        assertNull(actingChipStop(NotActing.acting.first(), stop))
        assertNull(actingChipStop(FakeActingSource(false).acting.first(), stop))
        actingChipStop(FakeActingSource(true).acting.first(), stop)?.invoke()
        assertEquals(1, stops)
    }
}
