package example.hq.spike.ui.chat

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.data.LaneReading
import example.hq.spike.data.OWN_AGENT
import example.hq.spike.data.LaneReport
import example.hq.spike.data.LaneWindow
import example.hq.spike.data.WatchedSession
import example.hq.spike.data.WorkItem
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The circles over the chat and the details a tap opens. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h1200dp-xxhdpi")
class HelperStoryRowTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private fun session(id: String, label: String, harness: String = "claude-code", running: Boolean = true, wake: Boolean = false) =
        WatchedSession(id, label, harness, "working", running, wake, "T-1", taskTitle = "Fix the build", host = "mac", cwd = "/work/hq/", goal = "Make CI green")

    private val lanes = LaneReport(true, listOf(LaneReading("claude", listOf(LaneWindow("the week", 38.0, null, false, false, false, null)), "live", null, 30)))

    private fun helper(id: String, title: String = id, agent: String = "claude-code", waiting: Boolean = false) =
        WorkItem(id = id, job = false, waiting = waiting, title = title, since = "", agent = agent, host = "mac")

    private fun row(sessions: SessionsUi, work: List<WorkItem>, onOpen: (String) -> Unit = {}) {
        rule.setContent { HqTheme { CompositionLocalProvider(LocalWorkHelpers provides work) { HelperStoryRow(sessions, onOpen) } } }
    }

    @Test fun hqsOwnHelpersGetACircleThatSaysWhereTheyRun() {
        row(SessionsUi(), listOf(helper("r1", "Read the notes", agent = OWN_AGENT)))
        rule.onNodeWithContentDescription("HQ, this phone, Read the notes").assertIsDisplayed()
    }

    @Test fun thereIsOneCirclePerHelperInTheWorkListAndNoMore() {
        // "old" is a session the chat still holds as running that Work no longer lists, and "s2" one the chat does not watch.
        row(SessionsUi(sessions = listOf(session("s1", "Fix the build"), session("old", "Finished"))), listOf(helper("s1"), helper("s2", "Review", agent = "codex")))
        rule.onNodeWithContentDescription("Fix the build").assertIsDisplayed()
        rule.onNodeWithContentDescription("Review").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithTag("story-old").fetchSemanticsNodes().size)
    }

    @Test fun noCircleDrawsWhileNoHelperRuns() {
        row(SessionsUi(sessions = listOf(session("a", "Fix"))), emptyList())
        assertEquals(0, rule.onAllNodesWithTag("helper-stories").fetchSemanticsNodes().size)
    }

    @Test fun eachRunningHelperIsACircleWithItsNameAndTheAllowanceInItsLabel() {
        row(SessionsUi(sessions = listOf(session("a", "Fix the build"), session("b", "Sort receipts", harness = "codex")), lanes = lanes), listOf(helper("a"), helper("b")))
        rule.onNodeWithContentDescription("Fix the build, 62% of allowance left").assertIsDisplayed()
        rule.onNodeWithContentDescription("Sort receipts").assertIsDisplayed()
    }

    @Test fun aHelperWaitingOnAnAnswerSaysSoToAScreenReader() {
        row(SessionsUi(sessions = listOf(session("a", "Fix"))), listOf(helper("a", waiting = true)))
        rule.onNodeWithContentDescription("Fix, Waiting for an answer").assertIsDisplayed()
    }

    @Test fun tappingACircleOpensThatHelper() {
        val opened = mutableListOf<String>()
        row(SessionsUi(sessions = listOf(session("a", "Fix"), session("b", "Sort"))), listOf(helper("a"), helper("b"))) { opened += it }
        rule.onNodeWithContentDescription("Sort").performClick()
        assertEquals(listOf("b"), opened)
    }

    @Test fun theDetailsSayWhatItWorksOnWhereAndOnWhichComputerAndHaveNoDriveSwitch() {
        rule.setContent { HqTheme { HelperDetailSheet(SessionsUi(sessions = listOf(session("a", "Fix the build")), openId = "a", lanes = lanes), ChatActions()) } }
        rule.onNodeWithText("Make CI green").assertIsDisplayed()
        rule.onNodeWithText("hq\n/work/hq/").assertIsDisplayed()
        rule.onNodeWithText("Your mac").assertIsDisplayed()
        rule.onNodeWithText("62% left of the week", substring = true).assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Let HQ drive").fetchSemanticsNodes().size)
    }

    @Test fun stopWatchingInTheDetailsStopsThatHelper() {
        val stopped = mutableListOf<String>()
        rule.setContent { HqTheme { HelperDetailSheet(SessionsUi(sessions = listOf(session("a", "Fix the build")), openId = "a"), ChatActions(onStopWatching = { stopped += it })) } }
        rule.onNodeWithContentDescription("Stop watching Fix the build").performClick()
        assertEquals(listOf("a"), stopped)
    }

    @Test fun theDetailsOpenTheHelperToAnswerOrStopIt() {
        val opened = mutableListOf<String>()
        rule.setContent { HqTheme { HelperDetailSheet(SessionsUi(sessions = listOf(session("a", "Fix the build")), openId = "a"), ChatActions()) { opened += it } } }
        rule.onNodeWithText("Answer, steer or stop").performClick()
        assertEquals(listOf("a"), opened)
    }
}
