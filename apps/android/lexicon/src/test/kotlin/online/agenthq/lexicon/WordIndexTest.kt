package online.agenthq.lexicon

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class WordIndexTest {
    private val index = WordIndex(listOf("the", "help", "world", "because", "receive", "hello", "hell", "a"))

    @Test
    fun membershipAndRank() {
        assertTrue(index.contains("hello"))
        assertFalse(index.contains("helo"))
        assertEquals(2, index.rankOf("world"))
        assertEquals(-1, index.rankOf("Hello"))
        assertEquals(-1, index.rankOf(""))
    }

    @Test
    fun oneEditOfEachKind() {
        assertEquals("the", index.lookup("teh").first().word)       // swap
        assertEquals("hello", index.lookup("helo").first().word)   // missing letter beats the more common wrong-letter help
        assertEquals("world", index.lookup("worlds").first().word)  // extra letter
        assertEquals("world", index.lookup("wirld").first().word)   // wrong letter
        assertEquals(1, index.lookup("teh").first().distance)
    }

    @Test
    fun twoEditsAreFoundAndThreeAreNot() {
        assertEquals(2, index.lookup("becausxx").first { it.word == "because" }.distance)
        assertTrue(index.lookup("bcs").isEmpty())
        assertTrue(index.lookup("receive", maxDistance = 1).all { it.distance <= 1 })
    }

    @Test
    fun closerThenMoreCommon() {
        val result = index.lookup("hel")
        assertEquals(listOf("help", "hell"), result.take(2).map { it.word })
        assertTrue(result.drop(2).all { it.distance == 2 })
    }

    @Test
    fun unsupportedInputFindsNothing() {
        assertTrue(index.lookup("").isEmpty())
        assertTrue(index.lookup("abc123").isEmpty())
        assertTrue(index.lookup("naïve").isEmpty())
        assertTrue(index.lookup("a".repeat(50)).isEmpty())
    }

    @Test
    fun longWordsMatchOnTheirPrefixThenTheFullDistance() {
        val long = WordIndex(listOf("international", "internet"))
        assertEquals("international", long.lookup("internatonal").first().word)
        assertTrue(long.lookup("internationalizatio").isEmpty())
    }

    @Test
    fun repeatedLookupsAreIndependent() {
        val first = index.lookup("teh").map { it.word }
        index.lookup("wirld")
        assertEquals(first, index.lookup("teh").map { it.word })
    }
}
