package online.agenthq.keys

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The keys on a screen wide enough for them to sit as on a hardware keyboard. */
class TabletLayoutTest {
    private val letters = KeyboardLayout(tablet = true)
    private val symbols = KeyboardLayout(page = Page.SYMBOLS, tablet = true)

    @Test
    fun editingKeysSitWhereAHardwareKeyboardHasThem() {
        val rows = letters.rows
        assertEquals(listOf("1234567890", "qwertyuiop'", "asdfghjkl", "zxcvbnm,.", "@ -"), rows.map { row ->
            row.filter { it.action == KeyAction.TEXT }.joinToString("") { it.label }
        })
        assertEquals(KeyAction.BACKSPACE, rows[0].last().action)
        assertEquals(KeyAction.ENTER, rows[2].last().action)
        assertEquals(listOf(KeyAction.SHIFT, KeyAction.SHIFT), listOf(rows[3].first().action, rows[3].last().action))
    }

    @Test
    fun everyRowIsAsWideSoAKeyIsAboutTheSameSizeInEach() {
        for (layout in listOf(letters, symbols)) {
            for (row in layout.rows) assertEquals(11.2f, row.sumOf { it.weight.toDouble() }.toFloat(), 0.001f)
        }
    }

    @Test
    fun theSymbolsLoseNoSignOfThePhoneLayout() {
        val phone = KeyboardLayout(page = Page.SYMBOLS).rows.flatten().map { it.label }.toSet() - "123"
        val here = symbols.rows.flatten().map { it.label }.toSet()
        assertTrue("missing ${phone - here}", here.containsAll(phone))
    }

    @Test
    fun aTouchInTheIndentOfTheHomeRowIsTheFirstLetter() {
        val at = keyAt(letters.rows, 0.001f, 0.5f)
        assertEquals("a", letters.rows[at.row][at.column].label)
    }

    @Test
    fun theKeysStayATabletsAcrossPagesAndAPhoneOnItsSideIsUntouched() {
        val turned = letters.after(Key("123", KeyAction.SWITCH_PAGE))
        assertEquals(symbols.rows, turned.rows)
        assertEquals(KeyboardLayout(compact = true).rows, KeyboardLayout(compact = true, tablet = true).rows)
    }

    @Test
    fun anAddressBoxKeepsItsOwnMarkBesideTheSpaceBar() {
        fun beside(kind: FieldKind) = KeyboardLayout.opening(Field(kind), compact = false, tablet = true).rows.last()[1].label
        assertEquals("@", beside(FieldKind.TEXT))
        assertEquals("@", beside(FieldKind.EMAIL))
        assertEquals("/", beside(FieldKind.WEB_ADDRESS))
    }

    @Test
    fun aSlideOnWideKeysNeedsNoLongerAThumbThanOnAPhone() {
        var steps = 0
        val touches = KeyTouches({ letters.rows }, object : KeyTouches.Listener {
            override fun landed(at: KeyPosition) = Unit
            override fun lifted(at: KeyPosition) = Unit
            override fun type(key: Key) = Unit
            override fun backspaceHeld(held: Boolean) = Unit
            override fun mayHold(finger: Long) = Unit
            override fun slideStarted() = true
            override fun slide(step: Int) { steps += step }
            override fun slideEnded() = Unit
        })
        touches.slideScale = 1f / 3
        touches.down(1L, 0.5f, 0.9f)
        // A twentieth of a tablet's width: nothing on the usual scale, a few characters on this one.
        touches.move(1L, 0.55f)
        assertTrue("steps: $steps", steps > 0)
    }
}
