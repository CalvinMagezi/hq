package example.hq.spike.ui.chat

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.data.TeamInfo
import example.hq.spike.data.TeamMember
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The team circle over the chat and the sheet its tap opens, with the one Stop for the whole team. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h1200dp-xxhdpi")
class TeamsViewTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private fun member(id: String, label: String, working: Boolean = true, waiting: Boolean = false, lead: Boolean = false, line: String = "", next: String = "") =
        TeamMember(id, label, "codex", "explorer", working, waiting, lead, "running", line, next)

    private fun team(live: Int = 2, waiting: Int = 0, state: String = "working") = TeamInfo(
        "t1", "Audit the vault", state, live, waiting, 2,
        listOf(member("lead", "Planner", working = false, lead = true), member("w1", "Explore notes", waiting = waiting > 0, line = "Read 12 notes", next = "Write the summary")),
        rollupReady = false,
    )

    @Test fun aWorkingTeamIsOneCircleWithItsGoalAndCountForAScreenReader() {
        rule.setContent { HqTheme { HelperStoryRow(SessionsUi(teams = listOf(team(live = 3, waiting = 1))), {}) } }
        rule.onNodeWithContentDescription("Audit the vault, 3 working · 1 waiting on you").assertIsDisplayed()
    }

    @Test fun aTeamThatIsNotWorkingDrawsNoCircle() {
        rule.setContent { HqTheme { HelperStoryRow(SessionsUi(teams = listOf(team(live = 0, state = "settled"))), {}) } }
        assertEquals(0, rule.onAllNodesWithTag("helper-stories").fetchSemanticsNodes().size)
    }

    @Test fun tappingTheCircleOpensThatTeam() {
        val opened = mutableListOf<String>()
        rule.setContent { HqTheme { HelperStoryRow(SessionsUi(teams = listOf(team())), {}, onOpenTeam = { opened += it }) } }
        rule.onNodeWithTag("team-t1").performClick()
        assertEquals(listOf("t1"), opened)
    }

    @Test fun theSheetListsEachMemberWithWhatItLastSaidAndItsNextStep() {
        rule.setContent { HqTheme { TeamSheet(SessionsUi(teams = listOf(team()), openTeamId = "t1"), ChatActions()) } }
        rule.onNodeWithText("Audit the vault").assertIsDisplayed()
        rule.onNodeWithText("Explore notes").assertIsDisplayed()
        rule.onNodeWithText("Last said: Read 12 notes").assertIsDisplayed()
        rule.onNodeWithText("Next: Write the summary").assertIsDisplayed()
        rule.onNodeWithText("Planner · Lead").assertIsDisplayed()
    }

    @Test fun stopAsksFirstAndOnlyTheConfirmStopsTheTeam() {
        val stopped = mutableListOf<String>()
        rule.setContent { HqTheme { TeamSheet(SessionsUi(teams = listOf(team(live = 2)), openTeamId = "t1"), ChatActions(onStopTeam = { stopped += it })) } }
        rule.onNodeWithTag("team-stop").performClick()
        assertEquals(emptyList<String>(), stopped)
        rule.onNodeWithText("This stops all 2 helpers still working on it. What they already wrote stays.").assertIsDisplayed()
        rule.onNodeWithTag("confirm-keep").performClick()
        assertEquals(emptyList<String>(), stopped)
        rule.onNodeWithTag("team-stop").performClick()
        rule.onNodeWithTag("confirm-act").performClick()
        assertEquals(listOf("t1"), stopped)
    }

    @Test fun aTeamWithNobodyWorkingHasNoStopButton() {
        rule.setContent { HqTheme { TeamSheet(SessionsUi(teams = listOf(team(live = 0, state = "settled")), openTeamId = "t1"), ChatActions()) } }
        assertEquals(0, rule.onAllNodesWithTag("team-stop").fetchSemanticsNodes().size)
    }
}
