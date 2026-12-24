package example.hq.spike.ui.shell

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.width
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h800dp-xxhdpi")
class NewButtonTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val taps = mutableListOf<String>()

    private fun show(rows: Int) = rule.setContent {
        HqTheme {
            val list = rememberLazyListState()
            Box(Modifier.fillMaxSize()) {
                LazyColumn(Modifier.fillMaxSize(), state = list) { items(rows) { Box(Modifier.height(80.dp)) } }
                NewButton("New task", list, Modifier.align(Alignment.BottomEnd), "Start an empty one", onLongClick = { taps += "long" }) { taps += "tap" }
            }
        }
    }

    private fun width() = rule.onNodeWithContentDescription("New task").getUnclippedBoundsInRoot().width

    @Test fun aListThatScrollsLeavesOnlyThePlusAndTheWordsAreStillReadOut() {
        show(rows = 40)
        rule.waitForIdle()
        assertEquals(56f, width().value, 0.5f)
        rule.onNodeWithContentDescription("New task").performClick()
        rule.onNodeWithContentDescription("New task").performTouchInput { longClick() }
        assertEquals(listOf("tap", "long"), taps)
    }

    @Test fun aShortListLeavesRoomForTheWords() {
        show(rows = 2)
        rule.waitForIdle()
        assertTrue("the words are shown", width() > 80.dp)
    }
}
