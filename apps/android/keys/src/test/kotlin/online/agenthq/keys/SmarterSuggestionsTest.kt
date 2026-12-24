package online.agenthq.keys

import online.agenthq.lexicon.WordList
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SmarterSuggestionsTest {
    private fun typed(text: String, start: Boolean = false) = suggest(TypedWord(text, start), shippedWords)
    private fun texts(s: Suggestions) = s.candidates.map { it.text }

    @Test
    fun apostrophesAndTheLonePronounComeBack() {
        assertEquals("don't", typed("dont").autoCorrect)
        assertEquals("I'm", typed("im").autoCorrect)
        assertEquals("Can't", typed("Cant", start = true).autoCorrect)
        assertEquals("I", typed("i").autoCorrect)
        assertNull(typed("I", start = true).autoCorrect)
        assertNull(typed("its").autoCorrect)
        assertNull(typed("were").autoCorrect)
    }

    @Test
    fun aWordBeingTypedShowsWhereItCanGo() {
        val s = typed("tomor")
        assertTrue("${texts(s)}", "tomorrow" in texts(s))
        val whole = typed("some")
        assertTrue("${texts(whole)}", "something" in texts(whole))
        assertNull(whole.autoCorrect)
        assertTrue(whole.candidates.none { it.typed })
    }

    @Test
    fun aNameIsCompletedButNeverCorrected() {
        val s = typed("Kamp")
        assertNull(s.autoCorrect)
        assertTrue(s.candidates.all { it.text.startsWith("Kamp") })
    }

    @Test
    fun aMissedSpaceIsOffered() {
        val s = typed("thankyou")
        assertTrue("${texts(s)}", "thank you" in texts(s))
    }

    @Test
    fun theNeighbouringKeyWinsOverAFarOne() {
        assertEquals(1, slip("wprd", "word"))
        assertEquals(2, slip("wxrd", "word"))
        assertEquals(0, slip("teh", "the"))
        assertEquals(0, slip("wrd", "word"))
        assertEquals(1, slip("woord", "word"))
        assertEquals(2, slip("woxd", "wood"))
        val tiny = WordList(listOf("cat", "cot"))
        // "p" sits beside "o", not "a", so "cpt" means "cot" although "cat" is the more common word.
        assertEquals("cot", suggest(TypedWord("cpt", false), tiny).autoCorrect)
    }
}
