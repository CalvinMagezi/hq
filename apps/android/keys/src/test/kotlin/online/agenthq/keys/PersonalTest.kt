package online.agenthq.keys

import online.agenthq.lexicon.WordIndex
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PersonalTest {
    private val dictionary = listOf("the", "send", "money", "good", "morning", "to", "ten", "i", "am")
    private val personal = Personal { it in dictionary }

    @Test
    fun aWordBecomesYoursOnTheSecondUseAndIsThenLeftAlone() {
        val index = WordIndex(dictionary)
        personal.learn(null, "Tez", midSentence = true)
        assertFalse(personal.knows("tez"))
        assertEquals("Ten", suggest(TypedWord("Tez", true), index, null, personal).autoCorrect)
        personal.learn(null, "Tez", midSentence = true)
        assertTrue(personal.knows("tez"))
        assertNull(suggest(TypedWord("Tez", true), index, null, personal).autoCorrect)
        assertEquals(listOf("Tez"), personal.completions("te", 3))
    }

    @Test
    fun takingACorrectionBackMakesTheWordYoursAtOnce() {
        personal.keep("boda", midSentence = false)
        assertTrue(personal.knows("boda"))
    }

    @Test
    fun whatUsuallyFollowsIsOfferedAfterTwice() {
        personal.learn("good", "morning", midSentence = true)
        assertEquals(emptyList<String>(), personal.next("good", 3))
        personal.learn("good", "morning", midSentence = true)
        assertEquals(listOf("morning"), personal.next("Good", 3))
    }

    @Test
    fun aSlipIsNeverOfferedBackAsTheNextWord() {
        repeat(1) { personal.learn("send", "mnoey", midSentence = true) }
        assertEquals(emptyList<String>(), personal.next("send", 3))
    }

    @Test
    fun nothingWithADigitOrAMarkIsHeld() {
        for (secret in listOf("canary2024", "482913", "p@ss", "a.b", "x")) {
            personal.learn("the", secret, midSentence = true)
            personal.keep(secret, midSentence = true)
        }
        assertEquals("", personal.save())
    }

    @Test
    fun whatWasLearnedComesBackAndCanBeForgotten() {
        repeat(2) { personal.learn("send", "money", midSentence = true) }
        // A new name is only paired once it is known, so it takes one use more.
        repeat(3) { personal.learn("to", "Nakato", midSentence = true) }
        val again = Personal { it in dictionary }.apply { load(personal.save()) }
        assertEquals(listOf("money"), again.next("send", 3))
        assertEquals(listOf("Nakato"), again.next("to", 3))
        assertTrue(again.knows("nakato"))
        again.forget()
        assertEquals("", again.save())
    }

    @Test
    fun theWordBeforeIsOnlyTakenWithinASentence() {
        assertEquals("good", previousWord("good "))
        assertEquals("don't", previousWord("I don't "))
        assertNull(previousWord("good. "))
        assertNull(previousWord("good\n"))
        assertNull(previousWord("good"))
        assertNull(previousWord("a@b "))
        assertEquals("morning" to 5, lastWord("good morning"))
        assertNull(lastWord("good "))
        assertNull(lastWord("see www.example"))
    }
}
