package online.agenthq.keys

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class KeyboardLayoutTest {
    @Test
    fun digitsStayOnTopOnBothPagesAndKeepLettersLowercase() {
        assertEquals("1234567890", KeyboardLayout(shifted = true).rows().first().joinToString("") { it.label })
        assertEquals(5, KeyboardLayout().rows().size)
        assertEquals(5, KeyboardLayout(symbols = true).rows().size)
    }

    @Test
    fun lettersAreInQwertyOrderWithEditingKeys() {
        val rows = KeyboardLayout().rows()
        assertEquals(listOf("1234567890", "qwertyuiop", "asdfghjkl", "zxcvbnm", ", ."), rows.map { row ->
            row.filter { it.action == KeyAction.TEXT }.joinToString("") { it.label }
        })
        assertEquals(KeyAction.SHIFT, rows[3].first().action)
        assertEquals(KeyAction.BACKSPACE, rows[3].last().action)
        assertEquals(KeyAction.SWITCH_PAGE, rows[4].first().action)
        assertEquals(KeyAction.ENTER, rows[4].last().action)
    }

    @Test
    fun noHideKeyAndTheSpacebarTakesTheRoomItFreed() {
        for (layout in listOf(KeyboardLayout(), KeyboardLayout(shifted = true), KeyboardLayout(symbols = true))) {
            val bottom = layout.rows().last()
            val space = bottom.single { it.label == " " }
            // The spacebar is at least 40% of the bottom row (it was 31% beside the old hide key) and is still the widest key.
            assertTrue(space.weight / bottom.sumOf { it.weight.toDouble() } >= 0.4)
            assertTrue(bottom.all { it.weight <= space.weight })
        }
    }

    @Test
    fun manualShiftUppercasesLettersAndCanBeCancelled() {
        val initial = KeyboardLayout()
        val shift = initial.rows()[3].first()
        val shifted = initial.after(shift)
        val letter = shifted.rows()[1].first()

        assertTrue(shifted.shifted)
        assertEquals("Q", letter.label)
        assertEquals(initial, shifted.after(shift))
    }

    @Test
    fun symbolsKeepEditingKeysAndReturnToLowercase() {
        val letters = KeyboardLayout(shifted = true)
        val symbols = letters.after(letters.rows().last().first())
        val rows = symbols.rows()

        assertEquals("1234567890", rows.first().joinToString("") { it.label })
        assertTrue(rows.flatten().any { it.label == "?" })
        assertFalse(rows.flatten().any { it.action == KeyAction.SHIFT })
        assertEquals(KeyAction.BACKSPACE, rows[3].last().action)
        assertEquals(KeyAction.ENTER, rows[4].last().action)
        assertEquals(KeyboardLayout(), symbols.after(rows[4].first()))
    }
}
