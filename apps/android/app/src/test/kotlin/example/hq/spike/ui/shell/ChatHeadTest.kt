package example.hq.spike.ui.shell

import androidx.activity.ComponentActivity
import androidx.compose.material3.Text
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.data.Connection
import example.hq.spike.testing.testWords
import example.hq.spike.ui.theme.HqTheme
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.usage.ChipTarget
import example.hq.spike.ui.usage.LineTone
import example.hq.spike.ui.usage.UsageLine
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** What the Chat head says and does, and how the Inbox is reached from the bar. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w390dp-h844dp-xxhdpi")
class ChatHeadTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private val openRouter = UsageLine("OpenRouter \$12.40 left", LineTone.Good, ChipTarget.AiService)

    @Test fun theHeadShortensUnder360dpAndNotAtIt() {
        assertTrue(ChatHead.narrow(340))
        assertTrue(ChatHead.narrow(359))
        assertFalse(ChatHead.narrow(360))
        assertFalse(ChatHead.narrow(390))
    }

    @Test fun theUsageLineColoursFollowItsTone() {
        assertEquals(Mts.BrandGreen, ChatHead.dot(LineTone.Good))
        assertEquals(Mts.Amber, ChatHead.dot(LineTone.Warn))
        assertEquals(Mts.Danger, ChatHead.dot(LineTone.Danger))
        assertEquals(Mts.InkMuted, ChatHead.text(LineTone.Good))
        assertEquals(Mts.Amber, ChatHead.text(LineTone.Warn))
        assertEquals(Mts.Danger, ChatHead.text(LineTone.Danger))
    }

    @Test fun theUsageLineTellsTalkBackWhatATapDoes() {
        assertEquals("HQ. OpenRouter \$12.40 left. Open usage", ChatHead.usageWords(testWords(), openRouter))
    }

    @Test fun theChatHeadShowsHqAndTheUsageLineWhileConnected() {
        rule.setContent { HqTheme { HqShell(needs = 2, usage = openRouter, status = Connection.Connected) { place -> Text("page $place") } } }
        // The head is one button for TalkBack: its words are the description, and the title and line are the texts beneath it.
        rule.onNodeWithContentDescription("HQ. OpenRouter \$12.40 left. Open usage").assertIsDisplayed()
        rule.onNodeWithText("HQ", useUnmergedTree = true).assertIsDisplayed()
        rule.onNodeWithText("OpenRouter \$12.40 left", useUnmergedTree = true).assertIsDisplayed()
        assertEquals(0, rule.onAllNodes(androidx.compose.ui.test.hasText("need you", substring = true)).fetchSemanticsNodes().size)
        rule.onNodeWithText("page Chat").assertIsDisplayed()
    }

    @Test fun aTapOnTheUsageLineTellsTheShellWhichPageItSpeaksFor() {
        var opened: ChipTarget? = null
        rule.setContent { HqTheme { HqShell(usage = openRouter, onUsage = { opened = it }) { Text("page") } } }
        rule.onNodeWithContentDescription("HQ. OpenRouter \$12.40 left. Open usage").performClick()
        assertEquals(ChipTarget.AiService, opened)
    }

    @Test fun whileHqIsNotConnectedTheConnectionWordsReplaceTheUsageLine() {
        rule.setContent { HqTheme { HqShell(usage = openRouter, status = Connection.Offline(0L)) { Text("page") } } }
        assertEquals(0, rule.onAllNodes(androidx.compose.ui.test.hasText("OpenRouter", substring = true)).fetchSemanticsNodes().size)
    }

    @Test fun onlyATapOnTheBarIsReportedAsATabTapWithWhetherThatPlaceWasOnScreen() {
        val taps = mutableListOf<Pair<Place, Boolean>>()
        rule.setContent { HqTheme { HqShell(onTab = { place, reselected -> taps += place to reselected }) { place -> Text("page $place") } } }
        val tab = androidx.compose.ui.test.hasText("Topics") and androidx.compose.ui.test.isSelectable()
        rule.onNode(tab).performClick()
        rule.onNode(tab).performClick()
        rule.runOnIdle { assertEquals(listOf(Place.Topics to false, Place.Topics to true), taps) }
    }

    @Test fun theInboxTabOpensTheInboxAsAWholeScreen() {
        rule.setContent { HqTheme { HqShell(needs = 2) { place -> Text("page $place") } } }
        rule.onNode(androidx.compose.ui.test.hasText("Inbox") and androidx.compose.ui.test.isSelectable()).performClick()
        rule.onNodeWithText("page Inbox").assertIsDisplayed()
        assertEquals(0, rule.onAllNodes(androidx.compose.ui.test.hasText("page Chat")).fetchSemanticsNodes().size)
        rule.onNodeWithTag("inbox-count", useUnmergedTree = true).assertIsDisplayed()
    }
}
