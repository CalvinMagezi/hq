package example.hq.spike.ui.inbox

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import example.hq.spike.ui.theme.HqTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Acting on the last card empties the Inbox; what came of it must still be said. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h800dp-xhdpi")
class LeftoverNoteTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test fun theOutcomeOfTheLastActionShowsOnAnEmptyInbox() {
        rule.setContent { HqTheme { InboxHome(InboxUi(loaded = true, batchNote = "Approved 3."), InboxActions()) {} } }
        rule.onNodeWithText("Approved 3.").assertIsDisplayed()
    }
}
