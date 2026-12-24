package example.hq.spike.ui.shell

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w390dp-h400dp-xxhdpi")
class BottomBarTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test fun theBarBadgeStopsAtNine() {
        assertEquals("9", Counts.navBadge(9))
        assertEquals("9+", Counts.navBadge(10))
        assertEquals("9+", Counts.navBadge(160))
    }

    @Test fun chatShowsNinePlusFromTen() {
        rule.setContent { HqTheme { BottomBar(Place.Notes, chatCount = 12) {} } }
        rule.onNodeWithText("9+", useUnmergedTree = true).assertIsDisplayed()
    }

    @Test fun theBarIsVaultChatAndTopics() {
        rule.setContent { HqTheme { BottomBar(Place.Chat, chatCount = 0) {} } }
        rule.onNodeWithText("Vault").assertIsDisplayed()
        rule.onNodeWithText("Chat").assertIsDisplayed()
        rule.onNodeWithText("Topics").assertIsDisplayed()
        assertEquals(0, rule.onAllNodes(androidx.compose.ui.test.hasText("Inbox")).fetchSemanticsNodes().size)
    }

    @Test fun aTapOnAPlaceSelectsIt() {
        var picked: Place? = null
        rule.setContent { HqTheme { BottomBar(Place.Chat, chatCount = 0) { picked = it } } }
        rule.onNodeWithText("Vault").performClick()
        assertEquals(Place.Notes, picked)
    }

    @Test fun chatSaysHowManyNeedYouToTalkBackWhenTheCountShows() {
        rule.setContent { HqTheme { BottomBar(Place.Notes, chatCount = 2) {} } }
        rule.onNodeWithContentDescription("Chat, 2 need you").assertIsDisplayed()
    }

    @Test fun noCountMeansNoChatBadge() {
        rule.setContent { HqTheme { BottomBar(Place.Notes, chatCount = 0) {} } }
        assertEquals(0, rule.onAllNodesWithTagCount("chat-count"))
    }

    @Test fun notesDotShowsWithoutANumber() {
        rule.setContent { HqTheme { BottomBar(Place.Chat, chatCount = 0, notesDot = true) {} } }
        rule.onNodeWithTag("notes-dot", useUnmergedTree = true).assertIsDisplayed()
    }

    @Test fun theTopicsTabSaysWhenHqIsWorkingOnOne() {
        rule.setContent { HqTheme { BottomBar(Place.Chat, chatCount = 0, topicsDot = true) {} } }
        rule.onNodeWithTag("topics-dot", useUnmergedTree = true).assertIsDisplayed()
        rule.onNodeWithContentDescription("Topics, HQ is working on one").assertIsDisplayed()
    }

    @Test fun theTopicsTabCountsNewAnswersInPlaceOfTheDot() {
        rule.setContent { HqTheme { BottomBar(Place.Chat, chatCount = 0, topicsDot = true, topicsUnread = 2) {} } }
        rule.onNodeWithTag("topics-count", useUnmergedTree = true).assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithTagCount("topics-dot"))
        rule.onNodeWithContentDescription("Topics, 2 have new answers").assertIsDisplayed()
    }

    @Test fun noDotUnlessAsked() {
        rule.setContent { HqTheme { BottomBar(Place.Chat, chatCount = 0) {} } }
        assertEquals(0, rule.onAllNodesWithTagCount("notes-dot"))
    }

    @Test fun theNotesDotHasWordsForTalkBack() {
        rule.setContent { HqTheme { BottomBar(Place.Chat, chatCount = 0, notesDot = true) {} } }
        rule.onNodeWithContentDescription("New in your Vault", useUnmergedTree = true).assertIsDisplayed()
    }

    /** Owner decision: Search lives on Vault (Notes) and Chat only; the other places have their own find or filter. */
    @Test fun searchIsHiddenWhenAPlaceHasNone() {
        rule.setContent { HqTheme { TopBar("Inbox", "Connected", androidx.compose.ui.graphics.Color.Gray, onSearch = {}, onSettings = {}, showSearch = false) } }
        rule.onNodeWithText("Inbox").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesDescribed("Search"))
    }
}

private fun androidx.compose.ui.test.junit4.ComposeTestRule.onAllNodesWithTagCount(tag: String) =
    onAllNodes(androidx.compose.ui.test.hasTestTag(tag), useUnmergedTree = true).fetchSemanticsNodes().size

private fun androidx.compose.ui.test.junit4.ComposeTestRule.onAllNodesDescribed(desc: String) =
    onAllNodes(androidx.compose.ui.test.hasContentDescription(desc)).fetchSemanticsNodes().size
