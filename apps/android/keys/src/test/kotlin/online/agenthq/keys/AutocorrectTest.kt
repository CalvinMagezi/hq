package online.agenthq.keys

import online.agenthq.lexicon.WordList
import android.text.InputType
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AutocorrectTest {
    private val words = shippedWords

    private fun word(text: String, start: Boolean = false) = TypedWord(text, start)
    private fun texts(s: Suggestions) = s.candidates.map { it.text }

    @Test
    fun commonTyposGetTheRightWordFirst() {
        for ((typo, fix) in listOf("teh" to "the", "recieve" to "receive", "becuase" to "because", "helo" to "hello")) {
            val s = suggest(word(typo), words)
            assertEquals("quotes the typed word", typo, s.candidates[0].text)
            assertTrue(s.candidates[0].typed)
            assertTrue("$typo -> $fix in ${texts(s)}", fix in texts(s).drop(1))
            assertTrue(s.candidates.size <= 3)
        }
    }

    @Test
    fun clearTyposAutoCorrect() {
        assertEquals("the", suggest(word("teh"), words).autoCorrect)
        assertEquals("receive", suggest(word("recieve"), words).autoCorrect)
        assertEquals("because", suggest(word("becuase"), words).autoCorrect)
    }

    @Test
    fun correctWordsAreLeftAlone() {
        for (w in listOf("the", "hello", "because", "keyboard")) {
            val s = suggest(word(w), words)
            assertNull(s.autoCorrect)
            assertTrue("only longer words: ${texts(s)}", s.candidates.all { !it.typed && it.text.startsWith(w) })
        }
    }

    @Test
    fun wordsTheListDoesNotHoldAreNotTurnedIntoOnesItDoes() {
        // Made up, or a name: a letter from across the keyboard, an odd first letter, a plural, a rare word nearby.
        for (w in listOf("wokka", "gwela", "tilapias", "zorp", "fimble", "blorts")) assertNull(w, suggest(word(w), words).autoCorrect)
    }

    @Test
    fun placesAndChatWordsFromHereAreKnownAndWrittenRight() {
        for (w in listOf("boda", "matooke", "webale", "ugx", "btw", "thx", "json", "async", "repos", "jinja")) {
            assertNull(w, suggest(word(w), words).autoCorrect)
        }
        for ((typed, written) in listOf("kampala" to "Kampala", "monday" to "Monday", "whatsapp" to "WhatsApp", "Github" to "GitHub")) {
            val s = suggest(word(typed), words)
            assertEquals(written, texts(s).first())
            assertNull("offered, not forced", s.autoCorrect)
        }
        texts(suggest(word("kampa"), words)).let { assertTrue("$it", "Kampala" in it) }
        assertEquals("October", suggest(word("octobr"), words).autoCorrect)
    }

    @Test
    fun aWordThatMayWantItsApostropheIsOnlyOffered() {
        for ((typed, meant) in listOf("lets" to "let's", "well" to "we'll", "its" to "it's", "ill" to "I'll")) {
            val s = suggest(word(typed), words)
            assertEquals(meant, texts(s).first())
            assertNull(s.autoCorrect)
        }
        assertEquals("they'll", suggest(word("theyll"), words).autoCorrect)
        assertEquals("tomorrow", suggest(word("tommorow"), words).autoCorrect)
    }

    @Test
    fun aCommonWordFarAwayDoesNotHoldBackAClearSlip() {
        assertEquals("which", suggest(word("wich"), words).autoCorrect)
    }

    @Test
    fun singleLettersAreLeftAlone() {
        assertEquals(Suggestions.None, suggest(word("x"), words))
        assertEquals(Suggestions.None, suggest(word("I", true), words))
    }

    @Test
    fun namesMidSentenceAreLeftAloneButSentenceStartsAreFixed() {
        assertEquals(Suggestions.None, suggest(word("Calvn"), words))
        assertEquals("The", suggest(word("Teh", true), words).autoCorrect)
        assertEquals(Suggestions.None, suggest(word("iPhne"), words))
        assertEquals(Suggestions.None, suggest(word("NASAA", true), words))
    }

    @Test
    fun caseIsCarriedOver() {
        assertEquals("The", matchCase("Teh", "the"))
        assertEquals("THE", matchCase("TEH", "the"))
        assertEquals("the", matchCase("teh", "the"))
    }

    @Test
    fun auto_correct_is_withheld_when_two_words_are_close_in_frequency() {
        val tiny = WordList(listOf("bat", "cat", "hat", "mat"))
        val s = suggest(word("zat"), tiny)
        assertNull(s.autoCorrect)
        assertEquals(listOf("zat", "bat", "cat"), texts(s))
    }

    @Test
    fun words_with_digits_urls_emails_and_apostrophes_are_not_read() {
        assertNull(typedWordBefore("abc123"))
        assertNull(typedWordBefore("see www.exampel"))
        assertNull(typedWordBefore("mail me@exampel"))
        assertNull(typedWordBefore("don't") )
        assertNull(typedWordBefore("naïve"))
        assertNull(typedWordBefore("well-knwn"))
        assertNull(typedWordBefore("hello "))
        assertNull(typedWordBefore(""))
    }

    @Test
    fun theWordBeforeTheCursorIsFoundWithItsSentencePosition() {
        assertEquals(TypedWord("teh", true), typedWordBefore("teh"))
        assertEquals(TypedWord("teh", false), typedWordBefore("I saw teh"))
        assertEquals(TypedWord("teh", true), typedWordBefore("It ended. teh"))
        assertEquals(TypedWord("teh", true), typedWordBefore("one\nteh"))
        assertEquals(TypedWord("teh", false), typedWordBefore("I saw (teh"))
        assertEquals(TypedWord("teh", true), typedWordBefore("Really? \"teh"))
    }

    @Test
    fun separators() {
        for (c in " ,.;:!?)") assertTrue(endsWord(c))
        for (c in "a1'-@") assertFalse(endsWord(c))
    }

    @Test
    fun suggestionsOnlyInPlainTextFields() {
        val text = InputType.TYPE_CLASS_TEXT
        assertTrue(suggestionsAllowed(text))
        assertTrue(suggestionsAllowed(text or InputType.TYPE_TEXT_FLAG_MULTI_LINE or InputType.TYPE_TEXT_VARIATION_LONG_MESSAGE))
        assertTrue(suggestionsAllowed(text or InputType.TYPE_TEXT_VARIATION_SHORT_MESSAGE))
        assertFalse(suggestionsAllowed(text or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS))
        for (v in listOf(
            InputType.TYPE_TEXT_VARIATION_PASSWORD, InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD,
            InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD, InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS,
            InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS, InputType.TYPE_TEXT_VARIATION_URI,
            InputType.TYPE_TEXT_VARIATION_PERSON_NAME, InputType.TYPE_TEXT_VARIATION_POSTAL_ADDRESS,
        )) assertFalse(suggestionsAllowed(text or v))
        assertFalse(suggestionsAllowed(InputType.TYPE_CLASS_NUMBER))
        assertFalse(suggestionsAllowed(InputType.TYPE_CLASS_PHONE))
        assertFalse(suggestionsAllowed(InputType.TYPE_NULL))
    }

    @Test
    fun lookupsAreFast() {
        val typos = listOf("teh", "recieve", "becuase", "helo", "wnderful", "keybord", "definately", "seperate", "accomodate", "zzzzzz")
        repeat(3) { for (t in typos) words.index.lookup(t) }
        val runs = 200
        val start = System.nanoTime()
        repeat(runs) { for (t in typos) words.index.lookup(t) }
        val perLookupMs = (System.nanoTime() - start) / 1e6 / (runs * typos.size)
        assertTrue("average lookup $perLookupMs ms", perLookupMs < 5.0)
    }
}
