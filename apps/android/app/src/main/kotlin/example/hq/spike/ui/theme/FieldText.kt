package example.hq.spike.ui.theme

import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue

/** What a text field shows and what it does when the person types. */
class FieldText(val value: TextFieldValue, val onChange: (TextFieldValue) -> Unit)

/**
 * The text of a field the screen keeps as a plain String (the chat draft), with a cursor that behaves.
 *
 * Compose's String field starts its cursor at the front and leaves it wherever it was when the text is
 * replaced from outside. So tapping Edit on a message, a quick reply that lands in the box, a suggestion
 * pill or a draft brought back all put the cursor before the first letter. Here an outside change moves
 * the cursor to the end, and typing is handed on exactly as before.
 *
 * The cursor is only moved when the String really changed from what this field last saw, never when it
 * merely lags a keystroke behind the field, so a letter typed fast is not taken back.
 */
@Composable
fun rememberFieldText(text: String, placed: CursorAt? = null, onText: (String) -> Unit): FieldText {
    val held = remember { mutableStateOf(TextFieldValue(text, TextRange(text.length))) }
    val seen = remember { arrayOf(text) }
    // Dictation writes words into the middle of the box and says where the cursor goes; a new count puts it there, once.
    val placedRev = remember { intArrayOf(placed?.rev ?: 0) }
    if (placed != null && placed.rev != placedRev[0]) {
        placedRev[0] = placed.rev
        held.value = TextFieldValue(text, TextRange(placed.at.coerceIn(0, text.length)))
        seen[0] = text
    }
    if (text != seen[0]) {
        if (outsideChange(seen[0], text, held.value.text)) held.value = TextFieldValue(text, TextRange(text.length))
        seen[0] = text
    }
    return FieldText(held.value) { next ->
        val typed = next.text != held.value.text
        held.value = next
        if (typed) onText(next.text)
    }
}

/** Where the cursor goes when the text is set from outside: [rev] goes up each time, [at] is the place. */
class CursorAt(val rev: Int, val at: Int)

/** True when a change from outside should put the cursor at the end: the String moved and the field does not already hold it. Kept apart so a test can pin the rule. */
internal fun outsideChange(seen: String, now: String, held: String): Boolean = now != seen && now != held
