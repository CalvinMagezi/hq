package example.hq.spike.ui.chat

import example.hq.spike.data.LaneReading
import example.hq.spike.data.LaneReport
import example.hq.spike.data.LaneWindow
import example.hq.spike.data.WatchedSession
import example.hq.spike.data.WorkItem
import example.hq.spike.ui.helpers.LaneTone
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HelperStoriesTest {
    private val now = Instant.parse("2026-12-19T10:00:00Z")

    private fun session(id: String, harness: String = "claude-code", label: String = "", running: Boolean = true, status: String = "working", wake: Boolean = false, cwd: String = "") =
        WatchedSession(id, label, harness, status, running, wake, "T-1", cwd = cwd)

    private fun lane(lane: String, used: Double?, warn: Boolean = false, block: Boolean = false) =
        LaneReading(lane, listOf(LaneWindow("the week", used, "2026-12-19T13:00:00Z", warn, block, false, null)), "live", null, 30)

    private fun helper(id: String, agent: String = "claude-code", job: Boolean = false, waiting: Boolean = false, title: String = "") =
        WorkItem(id = id, job = job, waiting = waiting, title = title, since = "", agent = agent)

    /** The circles when Work lists exactly the helpers the chat watches and counts as running. */
    private fun stories(ui: SessionsUi) =
        HelperStories.stories(ui, ui.live.map { helper(it.id, it.harness, waiting = it.needsAnswer) }, "Agent", "this phone", now)

    @Test fun eachKnownAgentGetsTwoLettersThatDoNotClash() {
        assertEquals("CL", HelperStories.initials("claude-code"))
        assertEquals("CX", HelperStories.initials("codex"))
        assertEquals("CP", HelperStories.initials("github-copilot"))
        assertEquals("CP", HelperStories.initials("copilot-cli"))
        assertEquals("AG", HelperStories.initials("antigravity"))
    }

    @Test fun anAgentWithNoEntryUsesItsFirstTwoLettersAndABlankOneAQuestionMark() {
        assertEquals("ZE", HelperStories.initials("zed-agent"))
        assertEquals("?", HelperStories.initials(""))
        assertEquals("?", HelperStories.initials("--"))
    }

    @Test fun theCirclesAreTheHelpersInTheWorkListInItsOrder() {
        val ui = SessionsUi(sessions = listOf(session("a"), session("old"), session("c", harness = "codex")))
        val work = listOf(helper("c", "codex"), helper("j", job = true), helper("a"), helper("x", "opencode", title = "Review"))
        val stories = HelperStories.stories(ui, work, "Agent", "this phone", now)
        // A job is not a helper, and a session Work no longer lists has no circle. One the chat does not watch leads to Work.
        assertEquals(listOf("c", "a", "x"), stories.map { it.id })
        assertEquals(listOf(false, false, true), stories.map { it.toWork })
        assertEquals("Review", stories.last().caption)
        assertTrue(HelperStories.stories(ui, emptyList(), "Agent", "this phone", now).isEmpty())
    }

    @Test fun theRingIsTheLanesRoomAndAnUnreadLaneIsNeverDrawnAsEmpty() {
        val ui = SessionsUi(
            sessions = listOf(session("a"), session("b", harness = "codex"), session("c", harness = "opencode")),
            lanes = LaneReport(true, listOf(lane("claude", 38.0), lane("codex", 97.0, warn = true, block = true))),
        )
        val by = stories(ui).associateBy { it.id }
        assertEquals(62, by.getValue("a").leftPercent)
        assertEquals(LaneTone.Ok, by.getValue("a").tone)
        assertEquals(3, by.getValue("b").leftPercent)
        assertEquals(LaneTone.Danger, by.getValue("b").tone)
        assertNull(by.getValue("c").leftPercent)
        assertEquals(LaneTone.Unknown, by.getValue("c").tone)
    }

    @Test fun beforeTheAllowanceIsReadOrWhenReadingIsOffTheRingHasNoAmount() {
        val s = listOf(session("a"))
        assertNull(stories(SessionsUi(sessions = s)).single().leftPercent)
        assertNull(stories(SessionsUi(sessions = s, lanes = LaneReport(false, listOf(lane("claude", 10.0))))).single().leftPercent)
    }

    @Test fun theCaptionIsTheLabelThenTheAgentThenAPlainWordAndAWaitingHelperIsMarked() {
        val ui = SessionsUi(sessions = listOf(session("a", label = "Fix tests", wake = true), session("b"), session("c", harness = "")))
        val by = stories(ui).associateBy { it.id }
        assertEquals("Fix tests", by.getValue("a").caption)
        assertTrue(by.getValue("a").waiting)
        assertEquals("claude-code", by.getValue("b").caption)
        assertEquals("Agent", by.getValue("c").caption)
    }

    @Test fun theSweepKeepsASliverForAnAllowanceNotQuiteSpentAndNothingForOneThatIs() {
        assertEquals(1f, HelperStories.sweepFraction(100), 0f)
        assertEquals(0.5f, HelperStories.sweepFraction(50), 0.001f)
        assertEquals(0.04f, HelperStories.sweepFraction(1), 0.001f)
        assertEquals(0f, HelperStories.sweepFraction(0), 0f)
    }

    @Test fun theFolderIsTheLastPartOfTheWorkingDirectory() {
        assertEquals("blog", HelperStories.folder(session("a", cwd = "/work/blog/")))
        assertEquals("", HelperStories.folder(session("a")))
    }
}
