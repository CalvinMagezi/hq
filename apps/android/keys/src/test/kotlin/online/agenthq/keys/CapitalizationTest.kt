package online.agenthq.keys

import android.text.InputType
import org.junit.Assert.assertEquals
import org.junit.Test

class CapitalizationTest {
    @Test
    fun ordinaryTextDefaultsToSentenceCaps() {
        val type = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
        assertEquals(InputType.TYPE_TEXT_FLAG_CAP_SENTENCES, requestedCapsMode(type))
    }

    @Test
    fun boxesForCodeAndWebBoxesThatAskForNoCapitalsGetNone() {
        assertEquals(0, requestedCapsMode(InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS))
        val web = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_WEB_EDIT_TEXT
        assertEquals(0, requestedCapsMode(web))
        assertEquals(InputType.TYPE_TEXT_FLAG_CAP_SENTENCES, requestedCapsMode(web or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES))
    }

    @Test
    fun editorCapsFlagsAreForwardedWithoutOtherFlags() {
        val sentence = InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
        val word = InputType.TYPE_TEXT_FLAG_CAP_WORDS
        val character = InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS
        for (flags in listOf(sentence, word, character, sentence or word or character)) {
            val type = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or flags
            assertEquals(flags, requestedCapsMode(type))
        }
    }

    @Test
    fun passwordEmailAndUriVariationsIgnoreCapsFlags() {
        val variations = listOf(
            InputType.TYPE_TEXT_VARIATION_PASSWORD,
            InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD,
            InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD,
            InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS,
            InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS,
            InputType.TYPE_TEXT_VARIATION_URI,
        )
        for (variation in variations) {
            val type = InputType.TYPE_CLASS_TEXT or variation or InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS
            assertEquals(0, requestedCapsMode(type))
        }
    }

    @Test
    fun nonTextFieldsNeverRequestCaps() {
        assertEquals(0, requestedCapsMode(InputType.TYPE_NULL))
        assertEquals(0, requestedCapsMode(InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_VARIATION_PASSWORD))
        assertEquals(0, requestedCapsMode(InputType.TYPE_CLASS_PHONE))
    }
}
