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

/** What the Chat head says and does: the Needs-you pill, its short form under 360 dp, the Chat tab's count, and the layer the pill opens. */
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

    @Test fun largeTextShortensThePillSoTheStatusIsNotCut() {
        assertFalse(ChatHead.shortPill(411, 1f))
        assertFalse(ChatHead.shortPill(360, 1f))
        assertTrue(ChatHead.shortPill(360, 1.15f))
        assertTrue(ChatHead.shortPill(411, 1.3f))
        assertTrue(ChatHead.shortPill(340, 1f))
        // Not connected: the status is the longer and the more urgent of the two.
        assertTrue(ChatHead.shortPill(411, 1f, connected = false))
    }

    @Test fun thePillSaysOneNeedsYouAndManyNeedYou() {
        val w = testWords()
        assertEquals("1 needs you", ChatHead.pillWords(w, 1))
        assertEquals("2 need you", ChatHead.pillWords(w, 2))
        assertEquals("99+ need you", ChatHead.pillWords(w, 140))
        assertNull(ChatHead.pillWords(w, 0))
    }

    @Test fun aNarrowPhoneShowsOnlyTheCount() {
        val w = testWords()
        assertEquals("2", ChatHead.pillText(w, 2, narrow = true))
        assertEquals("2 need you", ChatHead.pillText(w, 2, narrow = false))
        assertEquals("99+", ChatHead.pillText(w, 140, narrow = true))
        assertNull(ChatHead.pillText(w, 0, narrow = true))
    }

    @Test fun theChatTabCountsOnlyWhileThePersonIsInTheVault() {
        assertEquals(3, ChatHead.tabCount(Place.Notes, 3))
        assertEquals(0, ChatHead.tabCount(Place.Chat, 3))
        assertEquals(0, ChatHead.tabCount(Place.Inbox, 3))
        assertEquals(0, ChatHead.tabCount(Place.Tasks, 3))
        assertEquals(3, ChatHead.tabCount(Place.Topics, 3))
        assertEquals(0, ChatHead.tabCount(Place.Topics, 3, topicOpen = true))
        assertEquals(0, ChatHead.tabCount(Place.Notes, -1))
    }

    @Test fun theChatTabSaysItsCountToTalkBackOnlyWhenOneShows() {
        val w = testWords()
        assertEquals("Chat", ChatHead.tabWords(w, "Chat", 0))
        assertEquals("Chat, 1 needs you", ChatHead.tabWords(w, "Chat", 1))
        assertEquals("Chat, 4 need you", ChatHead.tabWords(w, "Chat", 4))
    }

    @Test fun theLayerSitsOverChatSoChatStaysTheCurrentPlace() {
        assertEquals(Place.Chat, ChatHead.headPlace(Place.Inbox))
        assertEquals(Place.Topics, ChatHead.headPlace(Place.Inbox, under = Place.Topics))
        assertEquals(Place.Chat, ChatHead.headPlace(Place.Chat))
        assertEquals(Place.Notes, ChatHead.headPlace(Place.Notes))
        assertEquals(Place.Tasks, ChatHead.headPlace(Place.Tasks))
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

    @Test fun thePillShowsTheWordsAndOpensNeedsYou() {
        var opened = 0
        rule.setContent { HqTheme { NeedsPill(2, narrow = false, onClick = { opened++ }) } }
        rule.onNodeWithText("2 need you").assertIsDisplayed()
        rule.onNodeWithText("2 need you").performClick()
        assertEquals(1, opened)
    }

    @Test fun onANarrowPhoneThePillShowsTheCountAndStillSaysTheWholeSentenceToTalkBack() {
        rule.setContent { HqTheme { NeedsPill(2, narrow = true, onClick = {}) } }
        rule.onNodeWithText("2").assertIsDisplayed()
        rule.onNodeWithContentDescription("2 need you").assertIsDisplayed()
    }

    @Test fun noRequestsMeansNoPill() {
        rule.setContent { HqTheme { NeedsPill(0, narrow = false, onClick = {}) } }
        assertEquals(0, rule.onAllNodes(androidx.compose.ui.test.hasText("need you", substring = true)).fetchSemanticsNodes().size)
    }

    @Test fun theChatHeadShowsHqAndTheUsageLineWhileConnected() {
        rule.setContent { HqTheme { HqShell(needs = 2, usage = openRouter, status = Connection.Connected) { place -> Text("page $place") } } }
        // The head is one button for TalkBack: its words are the description, and the title and line are the texts beneath it.
        rule.onNodeWithContentDescription("HQ. OpenRouter \$12.40 left. Open usage").assertIsDisplayed()
        rule.onNodeWithText("HQ", useUnmergedTree = true).assertIsDisplayed()
        rule.onNodeWithText("OpenRouter \$12.40 left", useUnmergedTree = true).assertIsDisplayed()
        rule.onNodeWithText("2 need you").assertIsDisplayed()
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

    @Test fun thePillOpensNeedsYouOverTheChatAndTheChatStaysBeneathIt() {
        rule.setContent { HqTheme { HqShell(needs = 2) { place -> Text("page $place") } } }
        assertEquals(0, rule.onAllNodesWithTagCount("needs-layer"))
        rule.onNodeWithText("2 need you").performClick()
        rule.onNodeWithTag("needs-layer").assertIsDisplayed()
        rule.onNodeWithText("page Inbox").assertIsDisplayed()
        rule.onNodeWithText("page Chat").assertIsDisplayed()
    }

    @Test fun onlyATapOnTheBarIsReportedAsATabTapWithWhetherThatPlaceWasOnScreen() {
        val taps = mutableListOf<Pair<Place, Boolean>>()
        rule.setContent { HqTheme { HqShell(onTab = { place, reselected -> taps += place to reselected }) { place -> Text("page $place") } } }
        val tab = androidx.compose.ui.test.hasText("Topics") and androidx.compose.ui.test.isSelectable()
        rule.onNode(tab).performClick()
        rule.onNode(tab).performClick()
        rule.runOnIdle { assertEquals(listOf(Place.Topics to false, Place.Topics to true), taps) }
    }

    @Test fun thePillAgainPutsTheLayerAway() {
        rule.setContent { HqTheme { HqShell(needs = 2) { place -> Text("page $place") } } }
        rule.onNodeWithText("2 need you").performClick()
        rule.onNodeWithText("2 need you").performClick()
        assertEquals(0, rule.onAllNodesWithTagCount("needs-layer"))
    }

    @Test fun aLinkToTheInboxOpensTheLayerAtStart() {
        rule.setContent { HqTheme { HqShell(startAt = Place.Inbox, needs = 1) { place -> Text("page $place") } } }
        rule.onNodeWithTag("needs-layer").assertIsDisplayed()
        rule.onNodeWithText("page Inbox").assertIsDisplayed()
    }

    @Test fun inTheVaultTheHeadHasNoPillAndTheChatTabHasTheCount() {
        rule.setContent { HqTheme { HqShell(startAt = Place.Notes, needs = 2) { place -> Text("page $place") } } }
        assertEquals(0, rule.onAllNodes(androidx.compose.ui.test.hasText("need you")).fetchSemanticsNodes().size)
        rule.onNodeWithTag("chat-count", useUnmergedTree = true).assertIsDisplayed()
    }
}

private fun androidx.compose.ui.test.junit4.ComposeTestRule.onAllNodesWithTagCount(tag: String) =
    onAllNodes(androidx.compose.ui.test.hasTestTag(tag), useUnmergedTree = true).fetchSemanticsNodes().size
