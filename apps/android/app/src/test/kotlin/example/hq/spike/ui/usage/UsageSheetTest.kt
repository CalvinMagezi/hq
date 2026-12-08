package example.hq.spike.ui.usage

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.Density
import example.hq.spike.testing.testWords
import example.hq.spike.ui.theme.HqTheme
import java.time.Instant
import java.time.ZoneId
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The usage sheet a tap on the usage line opens: what it draws, what it leaves out, and where its two links go. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w390dp-h844dp-xxhdpi")
class UsageSheetTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private val w = testWords()
    private val kampala = ZoneId.of("Africa/Kampala")

    /** The board's sheet, read from fixture routes, as the phone reads them: 18 hours before the reset. */
    private fun detail(name: String): UsageDetail {
        val snap = snapshotFixture(name, nowSeconds = Instant.parse("2026-12-03T06:00:00Z").epochSecond)!!
        return UsageSheetWords.detail(w, snap, Instant.parse("2026-12-03T06:00:00Z"), kampala)!!
    }

    private fun show(d: UsageDetail, onSpending: () -> Unit = {}, onService: () -> Unit = {}, onClose: () -> Unit = {}) {
        rule.setContent { HqTheme { UsageSheet(d, onSpending, onService, onClose) } }
    }

    @Test fun theSheetDrawsTheServiceWhatIsLeftWhatWasSpentAndTheDailyLimit() {
        show(detail("openrouter"))
        rule.onNodeWithText("OpenRouter").assertIsDisplayed()
        rule.onNodeWithText("Claude Sonnet").assertIsDisplayed()
        rule.onNodeWithText("\$12.40").assertIsDisplayed()
        rule.onNodeWithText("left").assertIsDisplayed()
        rule.onNodeWithText("SPENT").assertIsDisplayed()
        for ((label, amount) in listOf("Today" to "\$0.84", "This week" to "\$4.10", "This month" to "\$11.60")) {
            rule.onNodeWithText(label).assertIsDisplayed()
            rule.onNodeWithText(amount).assertIsDisplayed()
        }
        rule.onNodeWithText("Daily limit \$5.00").assertIsDisplayed()
        rule.onNodeWithText("\$0.84 used").assertIsDisplayed()
        rule.onNodeWithContentDescription("17 percent of the daily limit used").assertIsDisplayed()
        rule.onNodeWithText("Within the limit · resets in 18 h").assertIsDisplayed()
        rule.onNodeWithText("Limits reset at midnight UTC, which is ${w.clock(Instant.parse("2026-12-04T00:00:00Z"), kampala)} in Kampala.").assertIsDisplayed()
        rule.onNodeWithText("Spending limits").assertIsDisplayed()
        rule.onNodeWithText("Change the AI service").assertIsDisplayed()
    }

    @Test fun theTwoLinksGoToSpendingAndToTheAiService() {
        var spending = 0
        var service = 0
        show(detail("openrouter"), onSpending = { spending++ }, onService = { service++ })
        rule.onNodeWithText("Spending limits").performClick()
        assertEquals(1, spending)
        assertEquals(0, service)
        rule.onNodeWithText("Change the AI service").performClick()
        assertEquals(1, service)
    }

    @Test fun aTapOnTheDimmedScreenClosesIt() {
        var closed = 0
        show(detail("openrouter"), onClose = { closed++ })
        rule.onRoot().performTouchInput { click(Offset(20f, 20f)) }
        // The sheet slides away first and then says it is closed.
        rule.waitForIdle()
        assertEquals(1, closed)
    }

    @Test fun aServiceWithNoSpendNoBalanceAndNoLimitDrawsNoSuchRows() {
        show(detail("today"))
        rule.onNodeWithText("DeepSeek").assertIsDisplayed()
        // HQ's own record is shown, and says so; there is no balance and no daily limit to draw.
        rule.onNodeWithText("SPENT").assertIsDisplayed()
        rule.onNodeWithText("\$0.42").assertIsDisplayed()
        rule.onNodeWithText("From HQ's own record of what it sent.").assertIsDisplayed()
        rule.onNodeWithText("The service does not report a balance").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithTextCount("Daily limit", substring = true))
        assertEquals(0, rule.onAllNodesWithTextCount("left"))
        rule.onNodeWithText("Spending limits").assertIsDisplayed()
    }

    @Test fun aModelOnThePhoneSaysNothingIsBilled() {
        show(detail("local"))
        rule.onNodeWithText("This phone").assertIsDisplayed()
        rule.onNodeWithText("The model runs on this phone, so nothing is billed.").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithTextCount("SPENT"))
        assertEquals(0, rule.onAllNodesWithTextCount("Daily limit", substring = true))
        rule.onNodeWithText("Change the AI service").assertIsDisplayed()
    }

    @Test fun theCopilotPlanCountsRequests() {
        show(detail("copilot"))
        rule.onNodeWithText("GitHub Copilot").assertIsDisplayed()
        rule.onNodeWithText("912").assertIsDisplayed()
        rule.onNodeWithText("requests left").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithTextCount("SPENT"))
    }

    @Test fun aLimitCloseToItsEndIsToldInWordsAsWellAsColour() {
        show(detail("budget"))
        rule.onNodeWithText("Past your warning point · resets in 18 h").assertIsDisplayed()
        rule.onNodeWithContentDescription("85 percent of the daily limit used").assertIsDisplayed()
    }

    @Test fun withLargeTextTheThreeFiguresStackAndStayWhole() {
        rule.setContent {
            val d = LocalDensity.current
            CompositionLocalProvider(LocalDensity provides Density(d.density, fontScale = 2f)) { HqTheme { UsageSheet(detail("openrouter"), {}, {}, {}) } }
        }
        for (amount in listOf("\$0.84", "\$4.10", "\$11.60")) rule.onNodeWithText(amount).assertIsDisplayed()
        rule.onNodeWithTag("usage-meter").assertExists()
    }

    private fun androidx.compose.ui.test.junit4.AndroidComposeTestRule<*, *>.onAllNodesWithTextCount(text: String, substring: Boolean = false): Int =
        onAllNodes(androidx.compose.ui.test.hasText(text, substring = substring)).fetchSemanticsNodes().size
}
