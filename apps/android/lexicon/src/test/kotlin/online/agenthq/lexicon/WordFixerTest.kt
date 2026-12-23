package online.agenthq.lexicon

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class WordFixerTest {
    private val names = listOf("Zentrava", "Marlowick", "Quillfern", "Oduvale")
    private val fixer = WordFixer(english, names)

    private fun offered(text: String, from: WordFixer = fixer) = from.fixes(text).map { it.heard to it.options.first() }

    @Test fun aNameSplitInTwoIsOfferedWhole() {
        assertEquals(listOf("marlo wick" to "Marlowick"), offered("send the marlo wick invoice"))
    }

    @Test fun aWordThatSoundsLikeANameIsOffered() {
        assertEquals(listOf("quilfern" to "Quillfern"), offered("drive to quilfern tomorrow"))
        assertEquals(listOf("oduvail" to "Oduvale"), offered("open the oduvail notes"))
    }

    @Test fun ordinaryWordsAndRightNamesAreLeftAlone() {
        assertTrue(offered("please send the invoice to Zentrava today").isEmpty())
        assertTrue(offered("don't make a mark on the wall").isEmpty())
    }

    @Test fun aTurnedDownOfferIsNotMadeAgain() {
        val after = WordFixer(english, names, setOf("quilfern\tquillfern"))
        assertTrue(offered("drive to quilfern tomorrow", after).none { it.second == "Quillfern" })
    }

    @Test fun theRangesPointAtTheWords() {
        val text = "drive to quilfern tomorrow"
        val fix = fixer.fixes(text).single()
        assertEquals("quilfern", text.substring(fix.start, fix.end))
    }

    @Test fun spellingsThatSoundAlikeShareAKey() {
        assertEquals(soundKey("Kamira"), soundKey("camilla"))
        assertEquals(soundKey("phlox"), soundKey("flocks"))
        assertEquals(soundKey("Zentrava"), soundKey("sentrava"))
    }

    @Test fun distanceCountsASwapOnce() {
        assertEquals(1, WordFixer.distance("teh", "the"))
        assertEquals(2, WordFixer.distance("colour", "kolor"))
        assertEquals(0, WordFixer.distance("same", "same"))
    }

    private companion object {
        val english: WordIndex by lazy {
            val file = listOf("src/main/res/raw/words_en.txt", "lexicon/src/main/res/raw/words_en.txt").map(::File).first { it.exists() }
            WordIndex(file.readLines().filter { it.isNotEmpty() })
        }
    }
}
