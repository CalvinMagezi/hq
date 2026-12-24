package online.agenthq.lexicon

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WordMemoryTest {
    private fun memory() = WordMemory { english }

    @Test fun aWordBecomesTheirsOnTheSecondUse() {
        val memory = memory()
        memory.learn("ask the Zentrava team")
        assertTrue(memory.names().isEmpty())
        memory.learn("Zentrava is due")
        assertEquals(setOf("Zentrava"), memory.names())
    }

    @Test fun ordinaryWordsLinksAndKeysAreNeverLearned() {
        val memory = memory()
        val text = "please send the invoice today see https://zorblat.example.com/qwyx and /srv/blorvex key_zzqv9 me@vexil.example.com"
        memory.learn(text)
        memory.learn(text)
        assertEquals(emptySet<String>(), memory.names())
    }

    @Test fun whatASourceShowsCountsAtOnceAndIsReplaced() {
        val memory = memory()
        memory.given("topics", listOf("Oduvale pilot"))
        assertEquals(setOf("Oduvale"), memory.names())
        memory.given("topics", listOf("Quillfern farm"))
        assertEquals(setOf("Quillfern"), memory.names())
    }

    @Test fun whatIsKeptComesBack() {
        val first = memory()
        first.learn("Marlowick Marlowick")
        first.reject("Marlow", "Marlowick")
        first.given("topics", listOf("Oduvale"))
        val second = memory()
        second.load(first.save())
        assertEquals(setOf("Marlowick"), second.names())
        assertEquals(setOf("marlow\tmarlowick"), second.rejected())
    }

    @Test fun itSaysWhenThereIsNothingNewToKeep() {
        val memory = memory()
        assertFalse(memory.learn("please send the invoice"))
        assertTrue(memory.learn("ask Zentrava"))
        assertTrue(memory.given("topics", listOf("Oduvale")))
        assertFalse(memory.given("topics", listOf("Oduvale")))
    }

    @Test fun aFixFollowsItsWordsAndGoesWithThem() {
        val fix = WordFix(9, 17, "quilfern", listOf("Quillfern"))
        assertEquals(18, fix.placeIn("tomorrow drive to quilfern")?.start)
        assertNull(fix.placeIn("drive to Quillfern"))
        assertNull(fix.placeIn("drive to quilferns"))
    }

    private companion object {
        val english: WordIndex by lazy {
            val file = listOf("src/main/res/raw/words_en.txt", "lexicon/src/main/res/raw/words_en.txt").map(::File).first { it.exists() }
            WordIndex(file.readLines().filter { it.isNotEmpty() })
        }
    }
}
