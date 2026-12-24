package example.hq.spike.voice

import java.io.File
import java.nio.file.Files
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import online.agenthq.lexicon.WordList
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PersonalWordsTest {
    private val file = File(Files.createTempDirectory("words").toFile(), "speech/words.tsv")
    private fun words() =
        PersonalWords(file, { WordList(listOf("drive", "to", "the", "farm"), listOf("Kampala")) }, { emptyList() }, Dispatchers.Unconfined)

    private fun PersonalWords.offered(text: String) = runBlocking { fixes(text, 0, text.length).map { it.heard to it.options } }

    @Test fun aNameLearnedAfterTheFirstLookIsOfferedAndSurvivesARestart() {
        val words = words()
        assertEquals(emptyList<Any>(), words.offered("drive to quilfern"))
        words.given("topics", listOf("Quillfern"))
        assertEquals(listOf("quilfern" to listOf("Quillfern")), words.offered("drive to quilfern"))
        words.learn("Marlowick Marlowick")
        assertEquals(listOf("marlowik" to listOf("Marlowick")), words.offered("drive to marlowik"))
        assertEquals(listOf("marlowik" to listOf("Marlowick")), words().offered("drive to marlowik"))
        words.reject("quilfern", "Quillfern")
        assertEquals(emptyList<Any>(), words.offered("drive to quilfern"))
    }

    @Test fun nothingIsWrittenWhenNothingWasLearnedAndAKnownPlaceIsLeftAlone() {
        val words = words()
        words.learn("drive to the farm")
        assertFalse(file.exists())
        assertEquals(emptyList<Any>(), words.offered("drive to kampala"))
        words.learn("Oduvale")
        assertTrue(file.exists())
        assertFalse(File(file.path + ".tmp").exists())
    }
}
