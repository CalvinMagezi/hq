package example.hq.spike.ui.chat

import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollToIndex
import example.hq.spike.ui.theme.HqTheme
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w360dp-h760dp-xhdpi")
class ReadingPlaceTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @After fun clean() = ReadingPlace.forget()

    private fun said(n: Int) = UiMessage("m$n", Speaker.User, "Message number $n", createdAt = "2026-12-23T10:00:00Z")
    private fun rows(vararg n: Int): List<ChatItem> = n.map { ChatItem.Bubble(said(it)) }
    private fun at(n: Int, near: Boolean, newest: Int) = ReadingPlace.At("m$n", 12, near, "m$newest")

    @Test fun messagesThatCameMeanwhileDoNotMoveThePlace() {
        ReadingPlace.leave("a", at(3, near = false, newest = 9))
        assertEquals(1 to 12, ReadingPlace.of("a", rows(4, 3, 2)))
        assertEquals(3 to 12, ReadingPlace.of("a", rows(6, 5, 4, 3, 2)))
        assertNull("a row that is gone", ReadingPlace.of("a", rows(6, 5)))
        assertNull("another chat", ReadingPlace.of("b", rows(3)))
    }

    @Test fun aReaderByTheLatestComesBackToWhatIsNew() {
        ReadingPlace.leave("a", at(8, near = true, newest = 9))
        assertEquals(1 to 12, ReadingPlace.of("a", rows(9, 8, 7)))
        assertNull(ReadingPlace.of("a", rows(10, 9, 8, 7)))
    }

    @Test fun aSearchResultIsRunToOnce() {
        val focus = Focus("m1", 1)
        assertTrue(ReadingPlace.takeFocus(focus))
        assertFalse(ReadingPlace.takeFocus(focus))
        assertTrue("the same message asked for again", ReadingPlace.takeFocus(Focus("m1", 1)))
    }

    @Test fun theChatOpensWhereItWasLeftWhenComingBackFromAnotherPlace() {
        var state by mutableStateOf(ChatUiState(threadId = "a", messages = (1..60).map(::said)))
        var inChat by mutableStateOf(true)
        rule.setContent { HqTheme { if (inChat) ChatScreen(state, ChatActions()) } }
        rule.onNodeWithText("Message number 60").assertIsDisplayed()
        rule.onNode(hasScrollToIndexAction()).performScrollToIndex(30)
        rule.onNodeWithText("Message number 30").assertIsDisplayed()
        rule.runOnIdle { inChat = false }
        rule.runOnIdle { state = state.copy(messages = state.messages + said(61) + said(62)); inChat = true }
        rule.onNodeWithText("Message number 30").assertIsDisplayed()

        // Another chat has a place of its own.
        rule.runOnIdle { state = ChatUiState(threadId = "b", messages = (101..140).map(::said)) }
        rule.onNodeWithText("Message number 140").assertIsDisplayed()
        rule.runOnIdle { state = ChatUiState(threadId = "a", messages = (1..62).map(::said)) }
        rule.onNodeWithText("Message number 30").assertIsDisplayed()
    }
}
