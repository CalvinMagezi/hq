package online.agenthq.keys

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TypingFeelTest {
    @Test
    fun backspaceWaitsThenRepeatsThenTakesWholeWords() {
        assertEquals(Repeat(400, wholeWord = false), backspaceRepeat(1))
        assertFalse(backspaceRepeat(2).wholeWord)
        assertTrue(backspaceRepeat(2).delayMs < 100)
        assertTrue(backspaceRepeat(25).wholeWord)
        assertEquals(5, wordDeleteLength("send this"  + " "))
        assertEquals(4, wordDeleteLength("send this"))
        assertEquals(0, wordDeleteLength(""))
    }

    @Test
    fun secondSpaceEndsASentenceOnlyAfterAWord() {
        assertTrue(endsSentenceOnSecondSpace("here "))
        assertTrue(endsSentenceOnSecondSpace("(here) "))
        assertFalse(endsSentenceOnSecondSpace("here  "))
        assertFalse(endsSentenceOnSecondSpace(". "))
        assertFalse(endsSentenceOnSecondSpace("here"))
        assertFalse(endsSentenceOnSecondSpace(" "))
    }

    @Test
    fun doubleTappedShiftLocksCapitalsUntilTappedAgain() {
        val shift = KeyboardLayout().rows[3].first()
        val locked = KeyboardLayout().after(shift).after(shift, doubleTap = true)

        assertTrue(locked.capsLock)
        assertEquals("Q", locked.rows[1].first().label)
        assertEquals(KeyboardLayout(), locked.after(shift))
        assertEquals(KeyboardLayout(), locked.after(locked.rows.last().first()).after(Key("ABC", KeyAction.SWITCH_PAGE)))
    }

    @Test
    fun timingsReportTheMiddleAndTheSlowEnd() {
        KeyTimings.clear()
        assertNull(KeyTimings.summary())
        for (i in 1L..100L) KeyTimings.add(i)
        assertEquals(KeyTimings.Summary(100, 50, 95), KeyTimings.summary())
        KeyTimings.clear()
    }
}
