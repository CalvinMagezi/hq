package online.agenthq.keys

import android.text.InputType
import android.view.inputmethod.EditorInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FieldTest {
    private val text = InputType.TYPE_CLASS_TEXT

    @Test
    fun theKindOfBoxComesFromItsType() {
        assertEquals(FieldKind.NUMBER, fieldFor(InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_VARIATION_PASSWORD, 0).kind)
        assertEquals(FieldKind.PHONE, fieldFor(InputType.TYPE_CLASS_PHONE, 0).kind)
        assertEquals(FieldKind.DATE, fieldFor(InputType.TYPE_CLASS_DATETIME, 0).kind)
        assertEquals(FieldKind.EMAIL, fieldFor(text or InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS, 0).kind)
        assertEquals(FieldKind.WEB_ADDRESS, fieldFor(text or InputType.TYPE_TEXT_VARIATION_URI, 0).kind)
        assertEquals(FieldKind.TEXT, fieldFor(InputType.TYPE_NULL, 0).kind)
    }

    @Test
    fun enterShowsWhatItWillDo() {
        assertEquals(EnterKey.SEARCH, fieldFor(text, EditorInfo.IME_ACTION_SEARCH).enter)
        assertEquals(EnterKey.NEWLINE, fieldFor(text, EditorInfo.IME_ACTION_SEND or EditorInfo.IME_FLAG_NO_ENTER_ACTION).enter)
        assertEquals(EnterKey.NEWLINE, fieldFor(text, EditorInfo.IME_ACTION_NONE).enter)
        assertEquals(EnterKey.NEWLINE, fieldFor(text, EditorInfo.IME_ACTION_UNSPECIFIED).enter)
    }

    @Test
    fun onlyBoxesThatTakeProseAreCorrectedUnasked() {
        val lines = text or InputType.TYPE_TEXT_FLAG_MULTI_LINE
        val web = InputType.TYPE_TEXT_VARIATION_WEB_EDIT_TEXT
        assertTrue(correctsUnasked(lines))
        assertTrue(correctsUnasked(text or InputType.TYPE_TEXT_FLAG_AUTO_CORRECT))
        assertTrue(correctsUnasked(text or web or InputType.TYPE_TEXT_FLAG_AUTO_CORRECT))
        assertFalse(correctsUnasked(text))
        assertFalse(correctsUnasked(lines or web))
        assertFalse(correctsUnasked(lines or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS))
        assertFalse(correctsUnasked(text or InputType.TYPE_TEXT_VARIATION_PASSWORD or InputType.TYPE_TEXT_FLAG_AUTO_CORRECT))
    }
}
