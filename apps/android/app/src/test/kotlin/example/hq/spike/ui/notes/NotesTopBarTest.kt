package example.hq.spike.ui.notes

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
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
class NotesTopBarTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun show(title: String) = rule.setContent {
        val d = LocalDensity.current
        CompositionLocalProvider(LocalDensity provides Density(d.density, 1.6f)) {
            HqTheme { Box(Modifier.width(360.dp)) { TopBar(title, null, {}) { Box(Modifier.size(80.dp, 48.dp).testTag("end")) } } }
        }
    }

    @Test fun atLargeTextAShortTitleKeepsItsButtonBesideIt() {
        show("New note")
        val title = rule.onNodeWithText("New note").getUnclippedBoundsInRoot()
        val end = rule.onNodeWithTag("end").getUnclippedBoundsInRoot()
        assertTrue("same line", end.top < title.bottom && title.top < end.bottom)
        assertEquals(356f, end.right.value, 1f)
    }

    @Test fun atLargeTextALongTitleSendsItsButtonUnderItInLineWithTheText() {
        val name = "A very long note title that needs the room"
        show(name)
        val title = rule.onNodeWithText(name).getUnclippedBoundsInRoot()
        val end = rule.onNodeWithTag("end").getUnclippedBoundsInRoot()
        assertTrue("under the title", end.top >= title.bottom)
        assertEquals(16f, end.left.value, 1f)
    }
}
