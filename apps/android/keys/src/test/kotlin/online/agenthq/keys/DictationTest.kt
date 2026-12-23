package online.agenthq.keys

import org.junit.Assert.assertEquals
import org.junit.Test

class DictationTest {
    @Test
    fun spokenWordsJoinTheTextInFront() {
        assertEquals("Send it today", joinSpoken("", "send it today"))
        assertEquals(" Send it today", joinSpoken("Okay.", "send it today"))
        assertEquals("Send it", joinSpoken("Okay. ", "send it"))
        assertEquals(" and I will", joinSpoken("Call me", "and i will"))
        assertEquals("and", joinSpoken("Call me ", "and"))
        assertEquals("maybe", joinSpoken("(", "maybe"))
    }
}
