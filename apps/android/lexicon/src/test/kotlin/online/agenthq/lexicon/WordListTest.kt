package online.agenthq.lexicon

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class WordListTest {
    @Test
    fun completionsAreCommonLongerWordsInOrder() {
        val small = WordList(listOf("the", "there", "then", "them", "a")).completions
        assertEquals(listOf("there", "then"), small.of("the", 2))
        assertEquals(emptyList<String>(), small.of("t", 3))
        assertEquals(emptyList<String>(), small.of("zz", 3))
        assertEquals(emptyList<String>(), small.of("a-", 3))
    }

    @Test
    fun aPrefixLongerThanWhatIsPackedStillMatchesWhole() {
        val long = WordList(listOf("internationally", "internal", "internationale", "international")).completions
        assertEquals(listOf("internationally", "internationale"), long.of("international", 3))
        assertEquals(listOf("internationally", "internationale", "international"), long.of("internat", 3))
        assertEquals(emptyList<String>(), long.of("internationz", 3))
    }

    @Test
    fun anExtraWordIsKnownOfferedLastAndWrittenItsWay() {
        val words = WordList(listOf("the", "kampala", "kampong"), listOf("Kampala", "Kamuli", "boda"))
        assertEquals("nothing twice", 5, words.index.size)
        assertEquals("Kampala", words.written("kampala"))
        assertEquals("boda", words.written("boda"))
        assertEquals(listOf("kampala", "kampong", "kamuli"), words.completions.of("kam", 3))
    }

    @Test
    fun theRarestEnglishWordsAreNotOfferedButTheExtraOnesAre() {
        val many = List(30_000) { n -> "q" + n.toString().map { 'a' + (it - '0') }.joinToString("") }
        val words = WordList(many, listOf("Zanzibar"))
        assertEquals(emptyList<String>(), words.completions.of(many[25_000], 3))
        assertEquals(listOf("zanzibar"), words.completions.of("zan", 3))
    }

    @Test
    fun theExtraListIsLettersOnlyOneToALine() {
        val extra = listOf("src", "lexicon/src").map { File("$it/main/res/raw/words_extra.txt") }.first { it.exists() }.readLines()
        assertTrue(extra.all { word -> word.length > 1 && word.all { it in 'a'..'z' || it in 'A'..'Z' } })
        assertEquals(extra.size, extra.distinctBy { it.lowercase() }.size)
    }
}
