package example.hq.spike.voice

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DictationTest {
    @Test fun wordsIntoAnEmptyBoxKeepTheirCapital() {
        val s = Dictation.splice("", 0, "Check the invoice")
        assertEquals("Check the invoice", s.text)
        assertEquals(s.text.length, s.cursor)
    }

    @Test fun wordsAddedAfterAnUnfinishedSentenceJoinItWithOneSpaceAndNoCapital() {
        val s = Dictation.splice("I wanted us to see whether you are able to", 42, "continue with the plan")
        assertEquals("I wanted us to see whether you are able to continue with the plan", s.text)
        assertEquals(s.text.length, s.cursor)
    }

    @Test fun anExistingSpaceIsNotDoubled() {
        assertEquals("able to continue", Dictation.splice("able to ", 8, "continue").text)
    }

    @Test fun aNewSentenceAfterAFullStopKeepsItsCapital() {
        assertEquals("Send it. Then call John", Dictation.splice("Send it.", 8, "Then call John").text)
        assertEquals("Is it ready? Tell me", Dictation.splice("Is it ready? ", 13, "Tell me").text)
    }

    @Test fun theWordIKeepsItsCapitalMidSentence() {
        assertEquals("and then I think so", Dictation.splice("and then", 8, "I think so").text)
        assertEquals("and then I'll go", Dictation.splice("and then", 8, "I'll go").text)
    }

    @Test fun wordsInTheMiddleGetASpaceOnBothSidesAndTheCursorLandsBeforeTheRest() {
        val s = Dictation.splice("Call John about the invoice", 9, "and Mary")
        assertEquals("Call John and Mary about the invoice", s.text)
        assertEquals("Call John and Mary".length, s.cursor)
    }

    @Test fun noSpaceIsAddedBeforePunctuationThatFollows() {
        assertEquals("Call John and Mary, please", Dictation.splice("Call John, please", 9, "and Mary").text)
    }

    @Test fun aLoneLowercaseIBecomesThePronounAndNamesKeepTheirCapital() {
        assertEquals("then I think and I'm sure about Kampala", Dictation.splice("then", 4, "i think and i'm sure about Kampala").text)
    }

    @Test fun aSelectedStretchIsReplacedAndUndoGivesItBack() {
        val s = Dictation.splice("Ask about Bit tensor today", 10, "Bittensor", to = 20)
        assertEquals("Ask about Bittensor today", s.text)
        assertEquals("Ask about Bit tensor today", s.base)
    }

    @Test fun nothingSaidLeavesTheBoxAsItWas() {
        assertEquals("hello", Dictation.splice("hello", 5, "   ").text)
    }

    @Test fun aCursorOutsideTheTextIsPulledBackIn() {
        assertEquals("hello there", Dictation.splice("hello", 99, "there").text)
        assertEquals("Hi hello", Dictation.splice("hello", -4, "hi").text)
    }

    @Test fun undoTakesBackOnePieceAtATimeAndStopsOnceTheBoxWasEdited() {
        val log = DictationLog()
        val one = Dictation.splice("a", 1, "two")
        log.add(Spliced(one.text, one.cursor, "a", 1))
        val two = Dictation.splice(one.text, one.cursor, "three")
        log.add(Spliced(two.text, two.cursor, one.text, one.cursor))
        assertTrue(log.canUndo)
        assertEquals("a two", log.undo("a two three")!!.base)
        assertEquals("a", log.undo("a two")!!.base)
        assertFalse(log.canUndo)
        assertNull(log.undo("a"))
    }

    @Test fun anEditBetweenEndsTheChain() {
        val log = DictationLog()
        val s = Dictation.splice("a", 1, "two")
        log.add(Spliced(s.text, s.cursor, "a", 1))
        log.matches("a two!")
        assertFalse(log.canUndo)
        assertNull(log.undo("a two!"))
    }
}
