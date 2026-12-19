package online.agenthq.keys

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class KeyboardLayoutTest {
    @Test
    fun lettersAreInQwertyOrderWithEditingKeys() {
        val rows = KeyboardLayout().rows()
        assertEquals(listOf("qwertyuiop", "asdfghjkl", "zxcvbnm", ", ."), rows.map { row ->
            row.filter { it.action == KeyAction.TEXT }.joinToString("") { it.label }
        })
        assertEquals(KeyAction.SHIFT, rows[2].first().action)
        assertEquals(KeyAction.BACKSPACE, rows[2].last().action)
        assertEquals(KeyAction.SWITCH_PAGE, rows[3].first().action)
        assertEquals(KeyAction.ENTER, rows[3].last().action)
    }

    @Test
    fun shiftUppercasesOneLetterAndCanBeCancelled() {
        val initial = KeyboardLayout()
        val shift = initial.rows()[2].first()
        val shifted = initial.after(shift)
        val letter = shifted.rows().first().first()

        assertTrue(shifted.shifted)
        assertEquals("Q", letter.label)
        assertEquals(initial, shifted.after(letter))
        assertEquals(initial, shifted.after(shift))
        assertEquals(shifted, shifted.after(Key(",")))
    }

    @Test
    fun symbolsKeepEditingKeysAndReturnToLowercase() {
        val letters = KeyboardLayout(shifted = true)
        val symbols = letters.after(letters.rows().last().first())
        val rows = symbols.rows()

        assertEquals("1234567890", rows.first().joinToString("") { it.label })
        assertTrue(rows.flatten().any { it.label == "?" })
        assertFalse(rows.flatten().any { it.action == KeyAction.SHIFT })
        assertEquals(KeyAction.BACKSPACE, rows[2].last().action)
        assertEquals(KeyAction.ENTER, rows[3].last().action)
        assertEquals(KeyboardLayout(), symbols.after(rows[3].first()))
    }
}
