package example.hq.spike.ui.shell

import androidx.activity.ComponentActivity
import androidx.compose.material3.Text
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.text.TextLayoutResult
import example.hq.spike.data.Connection
import example.hq.spike.ui.theme.HqTheme
import example.hq.spike.ui.usage.ChipTarget
import example.hq.spike.ui.usage.LineTone
import example.hq.spike.ui.usage.UsageLine
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Under 360 dp Search, Spending and Settings fold into one More menu (board N-R-340-Chat); from 360 dp up the buttons stay. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w340dp-h760dp-xxhdpi")
class MoreMenuTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private val openRouter = UsageLine("OpenRouter \$12.40 left", LineTone.Good, ChipTarget.AiService)
    private val more = "Search, Spending and Settings"

    private fun count(description: String) = rule.onAllNodes(hasContentDescription(description)).fetchSemanticsNodes().size

    private fun shell(
        searched: () -> Unit = {}, spent: (() -> Unit)? = {}, settings: () -> Unit = {}, status: Connection = Connection.Connected,
        startAt: Place = Place.Chat, updateDot: Boolean = false,
    ) = rule.setContent {
        HqTheme {
            HqShell(
                startAt = startAt, needs = 2, usage = openRouter, status = status, onSearch = searched, onSpending = spent, spendingHint = "\$12.40 left",
                onSettings = settings, updateDot = updateDot,
            ) { Text("page") }
        }
    }

    @Test fun theRowsAreSearchWhereThePlaceHasOneSpendingWhileConnectedAndSettings() {
        assertEquals(listOf(MoreMenu.Entry.Search, MoreMenu.Entry.Spending, MoreMenu.Entry.Settings), MoreMenu.rows(showSearch = true, spending = true))
        assertEquals(listOf(MoreMenu.Entry.Spending, MoreMenu.Entry.Settings), MoreMenu.rows(showSearch = false, spending = true))
        assertEquals(listOf(MoreMenu.Entry.Search, MoreMenu.Entry.Settings), MoreMenu.rows(showSearch = true, spending = false))
        assertEquals(listOf(MoreMenu.Entry.Settings), MoreMenu.rows(showSearch = false, spending = false))
    }

    @Test fun underThreeSixtyOneButtonStandsInForSearchAndSettings() {
        shell()
        rule.onNodeWithContentDescription(more).assertIsDisplayed()
        rule.onNodeWithTag("more-button").assertIsDisplayed()
        assertEquals(0, count("Search"))
        assertEquals(0, count("Settings"))
        // The Needs-you count still sits beside it, and the usage line is still the head.
        rule.onNodeWithText("2").assertIsDisplayed()
        rule.onNodeWithContentDescription("HQ. OpenRouter \$12.40 left. Open usage").assertIsDisplayed()
    }

    @Test fun theMenuOpensOverADimmedScreenWithAllThreeRows() {
        shell()
        rule.onNodeWithTag("more-menu").assertDoesNotExist()
        rule.onNodeWithContentDescription(more).performClick()
        rule.onNodeWithTag("more-menu").assertIsDisplayed()
        rule.onNodeWithText("Search").assertIsDisplayed()
        rule.onNodeWithText("Spending").assertIsDisplayed()
        rule.onNodeWithText("\$12.40 left").assertIsDisplayed()
        rule.onNodeWithText("Settings").assertIsDisplayed()
    }

    @Test fun eachRowDoesItsThingAndClosesTheMenu() {
        var searched = 0
        var spent = 0
        var settings = 0
        shell(searched = { searched++ }, spent = { spent++ }, settings = { settings++ })
        rule.onNodeWithContentDescription(more).performClick()
        rule.onNodeWithText("Search").performClick()
        assertEquals(1, searched)
        rule.onNodeWithTag("more-menu").assertDoesNotExist()
        rule.onNodeWithContentDescription(more).performClick()
        rule.onNodeWithText("Spending").performClick()
        assertEquals(1, spent)
        rule.onNodeWithContentDescription(more).performClick()
        rule.onNodeWithText("Settings").performClick()
        assertEquals(1, settings)
        assertEquals(1, searched)
    }

    @Test fun aTapOnTheDimmedScreenClosesTheMenuAndDoesNothingElse() {
        var spent = 0
        shell(spent = { spent++ })
        rule.onNodeWithContentDescription(more).performClick()
        rule.onRoot().performTouchInput { click(Offset(10f, 600f)) }
        rule.onNodeWithTag("more-menu").assertDoesNotExist()
        assertEquals(0, spent)
    }

    @Test fun spendingIsLeftOutWhileHqIsNotConnectedAndWhenNothingIsWired() {
        shell(status = Connection.Offline(0L))
        rule.onNodeWithContentDescription(more).performClick()
        rule.onNodeWithText("Search").assertIsDisplayed()
        rule.onNodeWithText("Settings").assertIsDisplayed()
        assertEquals(0, rule.onAllNodes(androidx.compose.ui.test.hasText("Spending")).fetchSemanticsNodes().size)
    }

    @Test fun aPlaceWithNoSearchHoldsOnlySpendingAndSettings() {
        shell(startAt = Place.Tasks)
        rule.onNodeWithContentDescription(more).performClick()
        rule.onNodeWithText("Spending").assertIsDisplayed()
        rule.onNodeWithText("Settings").assertIsDisplayed()
        assertEquals(0, rule.onAllNodes(androidx.compose.ui.test.hasText("Search")).fetchSemanticsNodes().size)
    }

    @Test fun anUpdateReadyIsShownOnTheButtonAndOnTheSettingsRow() {
        shell(updateDot = true)
        rule.onNodeWithTag("update-dot", useUnmergedTree = true).assertIsDisplayed()
        rule.onNodeWithContentDescription(more).performClick()
        rule.onNodeWithTag("more-update-dot", useUnmergedTree = true).assertIsDisplayed()
        rule.onNodeWithContentDescription("Settings, update ready").assertIsDisplayed()
    }

    @Test @Config(qualifiers = "w360dp-h760dp-xxhdpi") fun atThreeSixtyTheButtonsStayAndThereIsNoMenu() {
        shell()
        rule.onNodeWithContentDescription("Search").assertIsDisplayed()
        rule.onNodeWithContentDescription("Settings").assertIsDisplayed()
        assertEquals(0, count(more))
        rule.onNodeWithTag("more-button").assertDoesNotExist()
    }

    @Test @Config(qualifiers = "w390dp-h844dp-xxhdpi") fun onAWidePhoneTheButtonsStayToo() {
        shell()
        rule.onNodeWithContentDescription("Search").assertIsDisplayed()
        rule.onNodeWithContentDescription("Settings").assertIsDisplayed()
        assertEquals(0, count(more))
    }

    @Test @Config(fontScale = 1.6f) @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun atLargeTextTheHintGivesWayAndTheNameStaysWhole() {
        shell()
        rule.onNodeWithTag("more-button").performClick()
        rule.waitForIdle()
        val name = mutableListOf<TextLayoutResult>()
        rule.onNodeWithText("Spending", useUnmergedTree = true).fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action!!(name)
        assertEquals("Spending".length, name.single().getLineEnd(0, visibleEnd = true))
    }
}
