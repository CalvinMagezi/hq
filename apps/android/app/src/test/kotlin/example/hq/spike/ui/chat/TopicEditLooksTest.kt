package example.hq.spike.ui.chat

import androidx.activity.ComponentActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import example.hq.spike.data.EditImpact
import example.hq.spike.data.TopicRef
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w360dp-h760dp-xhdpi")
class TopicEditLooksTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val ref = TopicRef("t1", "coffee-supplier", "Coffee supplier")
    private val drop = EditDrop(EditImpact(4, listOf(ref)), "1", "x", emptyList(), emptyList(), fromComposer = true)

    private fun show(fontScale: Float = 1f, content: @Composable () -> Unit) = rule.setContent {
        HqTheme { CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, fontScale)) { content() } }
    }

    private fun cut(text: String): Boolean {
        val results = mutableListOf<TextLayoutResult>()
        rule.onNodeWithText(text, useUnmergedTree = true).fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action!!(results)
        return results.single().getLineEnd(0, visibleEnd = true) < text.length
    }

    @Test fun atLargeTextTheButtonsGoUnderEachOtherInsteadOfLosingWords() {
        var went = 0
        show(fontScale = 1.6f) { EditDropBar(drop, TopicEditActions(onDropGo = { went++ })) }
        assertFalse(cut("Keep it as it is"))
        assertFalse(cut("Go ahead"))
        val keep = rule.onNodeWithText("Keep it as it is").getBoundsInRoot()
        val go = rule.onNodeWithText("Go ahead").getBoundsInRoot()
        assertTrue("one above the other", go.top >= keep.bottom)
        rule.onNodeWithText("Go ahead").performClick()
        assertEquals(1, went)
    }

    @Test fun atNormalTextTheButtonsShareALine() {
        show { EditDropBar(drop, TopicEditActions()) }
        assertEquals(rule.onNodeWithText("Keep it as it is").getBoundsInRoot().top, rule.onNodeWithText("Go ahead").getBoundsInRoot().top)
    }

    @Test fun eachStepIsHeadedByWhatItDoes() {
        show { TopicFixSheet(TopicFix(ref, step = FixStep.Rename), TopicEditActions()) }
        rule.onNodeWithText("Rename").assertIsDisplayed()
        rule.onNodeWithText("Fix this topic").assertDoesNotExist()
        rule.onNodeWithText("HQ will sometimes file things wrong.").assertDoesNotExist()
        // The field starts under the title, not 8 dp to its left.
        assertEquals(24.dp, rule.onNodeWithText("New name").getBoundsInRoot().left)
    }
}
