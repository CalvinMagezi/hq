package example.hq.spike.ui.theme

import androidx.activity.ComponentActivity
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.performTextInput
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
@Config(sdk = [35], qualifiers = "w390dp-h1200dp-xxhdpi")
class FieldTextTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private var draft by mutableStateOf("")
    private val heard = mutableListOf<String>()

    private fun show(start: String) {
        draft = start
        rule.setContent {
            val field = rememberFieldText(draft) { draft = it; heard += it }
            BasicTextField(value = field.value, onValueChange = field.onChange)
        }
    }

    private fun cursor() = rule.onNode(hasSetTextAction()).fetchSemanticsNode().config.getOrNull(SemanticsProperties.TextSelectionRange)

    private fun text() = rule.onNode(hasSetTextAction()).fetchSemanticsNode().config.getOrNull(SemanticsProperties.EditableText)?.text

    @Test fun aDraftBroughtBackOpensWithTheCursorAtTheEnd() {
        show("Check the backup")
        rule.waitForIdle()
        assertEquals(16, cursor()?.start)
        assertEquals(16, cursor()?.end)
    }

    @Test fun textReplacedFromOutsideMovesTheCursorToTheEnd() {
        show("Hi")
        rule.waitForIdle()
        draft = "Edit this message"
        rule.waitForIdle()
        assertEquals("Edit this message", text())
        assertEquals(17, cursor()?.start)
        draft = ""
        rule.waitForIdle()
        assertEquals("", text())
        draft = "A quick reply"
        rule.waitForIdle()
        assertEquals(13, cursor()?.start)
    }

    @Test fun typingIsHandedOnAndNotReplayed() {
        show("Hello")
        rule.waitForIdle()
        rule.onNode(hasSetTextAction()).performTextInput(" there")
        rule.waitForIdle()
        assertEquals("Hello there", draft)
        assertEquals("Hello there", text())
        assertEquals(listOf("Hello there"), heard)
    }

    @Test fun dictationPutsTheCursorWhereTheNewWordsEnd() {
        var placed by mutableStateOf(CursorAt(0, 12))
        draft = "Meet at noon"
        rule.setContent {
            val field = rememberFieldText(draft, { draft = it }, placed)
            BasicTextField(value = field.value, onValueChange = field.onChange)
        }
        rule.waitForIdle()
        assertEquals(12, cursor()?.start)
        // Words dictated into the middle: the cursor lands after them, not at the end of the box.
        draft = "Meet tomorrow at noon"
        placed = CursorAt(1, 13)
        rule.waitForIdle()
        assertEquals("Meet tomorrow at noon", text())
        assertEquals(13, cursor()?.start)
        assertEquals(13, cursor()?.end)
        // The same count again places nothing: the cursor the owner moves to is left alone.
        draft = "Meet tomorrow at noon!"
        rule.waitForIdle()
        assertEquals(22, cursor()?.start)
    }

    @Test fun onlyAChangeFromOutsideCountsAsOne() {
        assertTrue(outsideChange(seen = "a", now = "xyz", held = "a"))
        assertFalse("the draft caught up with what was typed", outsideChange(seen = "a", now = "ab", held = "ab"))
        assertFalse("the draft lags a keystroke behind the field", outsideChange(seen = "a", now = "a", held = "ab"))
        assertTrue("sending clears the draft", outsideChange(seen = "hello", now = "", held = "hello"))
    }
}
