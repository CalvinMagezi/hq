package online.agenthq.keys

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class KeyboardLayoutTest {
    @Test
    fun digitsStayOnTopOnBothPagesAndKeepLettersLowercase() {
        assertEquals("1234567890", KeyboardLayout(shifted = true).rows.first().joinToString("") { it.label })
        assertEquals(5, KeyboardLayout().rows.size)
        assertEquals(5, KeyboardLayout(page = Page.SYMBOLS).rows.size)
    }

    @Test
    fun lettersAreInQwertyOrderWithEditingKeys() {
        val rows = KeyboardLayout().rows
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
        for (layout in listOf(KeyboardLayout(), KeyboardLayout(shifted = true), KeyboardLayout(page = Page.SYMBOLS))) {
            val bottom = layout.rows.last()
            val space = bottom.single { it.label == " " }
            // The spacebar is at least 40% of the bottom row (it was 31% beside the old hide key) and is still the widest key.
            assertTrue(space.weight / bottom.sumOf { it.weight.toDouble() } >= 0.4)
            assertTrue(bottom.all { it.weight <= space.weight })
        }
    }

    @Test
    fun manualShiftUppercasesLettersAndCanBeCancelled() {
        val initial = KeyboardLayout()
        val shift = initial.rows[3].first()
        val shifted = initial.after(shift)
        val letter = shifted.rows[1].first()

        assertTrue(shifted.shifted)
        assertEquals("Q", letter.label)
        assertEquals(initial, shifted.after(shift))
    }

    @Test
    fun symbolsKeepEditingKeysAndReturnToLowercase() {
        val letters = KeyboardLayout(shifted = true)
        val symbols = letters.after(letters.rows.last().first())
        val rows = symbols.rows

        assertEquals("1234567890", rows.first().joinToString("") { it.label })
        assertTrue(rows.flatten().any { it.label == "?" })
        assertFalse(rows.flatten().any { it.action == KeyAction.SHIFT })
        assertEquals(KeyAction.BACKSPACE, rows[3].last().action)
        assertEquals(KeyAction.ENTER, rows[4].last().action)
        assertEquals(KeyboardLayout(), symbols.after(rows[4].first()))
    }

    private fun KeyboardLayout.typing(text: String) = text.fold(this) { at, c -> at.after(at.rows.flatten().first { it.label == c.toString() }) }

    @Test
    fun aSpaceAfterAMarkAndAnApostropheGoBackToTheLetters() {
        val symbols = KeyboardLayout(page = Page.SYMBOLS)
        assertEquals(Page.LETTERS, symbols.typing("? ").page)
        assertEquals(Page.LETTERS, symbols.typing("'").page)
        // "5 - 3" keeps its page until the mark has been typed.
        assertEquals(Page.SYMBOLS, symbols.typing(" -").page)
        assertEquals(Page.SYMBOLS, symbols.typing("!!").page)
    }

    @Test
    fun numberBoxesOpenOnAPadFromWhichEveryPageCanBeReached() {
        for (kind in listOf(FieldKind.NUMBER, FieldKind.PHONE, FieldKind.DATE)) {
            val pad = KeyboardLayout.opening(Field(kind), compact = false)
            assertEquals(Page.PAD, pad.page)
            assertTrue(pad.rows.all { it.size == 4 })
            assertEquals("0123456789", pad.rows.flatten().map { it.label }.filter { it.toIntOrNull() != null }.sorted().joinToString(""))
            val switch = Key("", KeyAction.SWITCH_PAGE)
            assertEquals(listOf(Page.SYMBOLS, Page.LETTERS, Page.PAD), generateSequence(pad.after(switch)) { it.after(switch) }.take(3).map { it.page }.toList())
        }
        assertTrue(KeyboardLayout.opening(Field(FieldKind.PHONE), false).rows.flatten().any { it.label == "+" })
    }

    @Test
    fun aPhoneOnItsSideGetsFewerRowsAndLosesNoSign() {
        val wide = KeyboardLayout(compact = true)
        val wideSymbols = KeyboardLayout(page = Page.SYMBOLS, compact = true)
        assertEquals(4, wide.rows.size)
        assertEquals(4, wideSymbols.rows.size)
        assertEquals(
            KeyboardLayout(page = Page.SYMBOLS).rows.flatten().map { it.label }.toSet(),
            wideSymbols.rows.flatten().map { it.label }.toSet(),
        )
    }

    @Test
    fun theMarkBesideTheSpaceBarSuitsTheBox() {
        fun beside(kind: FieldKind) = KeyboardLayout.opening(Field(kind), false).rows.last()[1].label
        assertEquals("@", beside(FieldKind.EMAIL))
        assertEquals("/", beside(FieldKind.WEB_ADDRESS))
        assertEquals(",", beside(FieldKind.TEXT))
    }
}
