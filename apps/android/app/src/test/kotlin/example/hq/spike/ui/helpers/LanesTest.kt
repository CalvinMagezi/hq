package example.hq.spike.ui.helpers

import example.hq.spike.data.HqClient.HelperRow
import example.hq.spike.data.LaneReading
import example.hq.spike.data.LaneReport
import example.hq.spike.data.LaneWindow
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LanesTest {
    private val now = Instant.parse("2026-12-17T20:00:00Z")

    private fun win(used: Double? = 40.0, label: String = "the week", warn: Boolean = false, block: Boolean = false, expired: Boolean = false, pace: Double? = null) =
        LaneWindow(label, used, "2026-12-17T23:00:00Z", warn, block, expired, pace)

    private fun reading(lane: String, vararg windows: LaneWindow, confidence: String = "live", reason: String? = null, age: Long = 30) =
        LaneReading(lane, windows.toList(), confidence, reason, age)

    private fun session(harness: String, agent: String = "working", status: String = "running", archived: Boolean = false, reachable: Boolean = true) =
        HelperRow("id-${harness}-${agent}-${System.nanoTime()}", harness, "", "native", "/w", status, agent, "", "", null, null, true, reachable, null, archived)

    private fun report(vararg r: LaneReading, enabled: Boolean = true) = LaneReport(enabled, r.toList())

    @Test fun whatIsLeftIsTheTightestWindowThatHasNotReset() {
        val board = Lanes.board(report(reading("codex", win(20.0, "5 hours"), win(62.0), win(99.0, "old", expired = true))), emptyList(), now)
        val l = board.lines.single()
        assertEquals(38, l.leftPercent)
        assertEquals("the week", l.window)
        assertEquals(3 * 3600L, l.resetsInSeconds)
        assertEquals(LaneTone.Ok, l.tone)
    }

    @Test fun theServersFlagsSetTheToneAndAPaceWarningNeedsNoFlag() {
        val board = Lanes.board(report(reading("claude", win(97.0, warn = true, block = true)), reading("codex", win(50.0, pace = 120.0))), emptyList(), now)
        assertEquals(LaneTone.Danger, board.lines.first { it.lane == "claude" }.tone)
        val codex = board.lines.first { it.lane == "codex" }
        assertEquals(LaneTone.Warn, codex.tone)
        assertEquals(120, codex.headingForPercent)
    }

    @Test fun anUnreadableAllowanceIsNeverZeroAndAQuietOneIsOneLine() {
        val r = report(reading("opencode", confidence = "unknown", reason = "not signed in"), reading("cursor", confidence = "unknown"))
        val board = Lanes.board(r, listOf(session("opencode")), now)
        val l = board.lines.single()
        assertEquals("opencode", l.lane)
        assertNull(l.leftPercent)
        assertEquals("not signed in", l.reason)
        assertEquals(1, l.running)
        assertEquals(listOf("cursor"), board.quiet)
    }

    @Test fun aStaleReadingSaysHowOldItIs() {
        val l = Lanes.board(report(reading("codex", win(), confidence = "stale", age = 7200)), emptyList(), now).lines.single()
        assertEquals(7200L, l.oldSeconds)
    }

    @Test fun lanesWithPeopleWaitingComeFirstAndCountsSkipArchivedEndedAndOffline() {
        val rows = listOf(
            session("codex"), session("claude-code", "blocked"), session("claude-code", "blocked"),
            session("codex", archived = true), session("codex", status = "exited"), session("codex", reachable = false),
        )
        val board = Lanes.board(report(reading("codex", win()), reading("claude", win())), rows, now)
        assertEquals(listOf("claude", "codex"), board.lines.map { it.lane })
        assertEquals(listOf(2 to 2, 1 to 0), board.lines.map { it.running to it.needs })
        assertEquals(LaneNext.Needs(2), board.next)
    }

    @Test fun withNobodyWaitingALaneAtItsBlockLineIsNextThenAllClear() {
        assertEquals(LaneNext.Low(listOf("claude")), Lanes.board(report(reading("claude", win(99.0, block = true))), emptyList(), now).next)
        assertEquals(LaneNext.Clear, Lanes.board(report(reading("codex", win())), listOf(session("codex")), now).next)
        assertNull(Lanes.board(null, emptyList(), now).next)
    }

    @Test fun aSamplerThatIsOffStillListsTheLanesHelpersRunOn() {
        val board = Lanes.board(report(reading("codex", win()), enabled = false), listOf(session("codex")), now)
        assertEquals(LaneTone.Unknown, board.lines.single().tone)
        assertTrue(board.lines.single().running == 1)
    }

    @Test fun onlyABoardWithNoReadingAtAllSaysSoOnceForAll() {
        assertTrue(Lanes.board(null, listOf(session("codex"), session("claude-code")), now).noneRead)
        assertFalse(Lanes.board(report(reading("codex", win())), listOf(session("codex"), session("claude-code")), now).noneRead)
        assertFalse(Lanes.board(null, emptyList(), now).noneRead)
    }

    @Test fun helperKindsMapToTheLaneTheServerMetersThemUnder() {
        assertEquals("claude", Lanes.laneOf("claude-code"))
        assertEquals("copilot", Lanes.laneOf("github-copilot"))
        assertEquals("agy", Lanes.laneOf("antigravity"))
        assertEquals("opencode", Lanes.laneOf("opencode"))
    }
}
