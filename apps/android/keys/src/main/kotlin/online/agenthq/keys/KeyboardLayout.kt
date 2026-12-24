package online.agenthq.keys

internal enum class KeyAction { TEXT, SHIFT, SWITCH_PAGE, BACKSPACE, ENTER }

internal data class Key(
    val label: String,
    val action: KeyAction = KeyAction.TEXT,
    val weight: Float = 1f,
    /** The mark that holding the key types, drawn small in its corner. */
    val hint: String? = null,
)

internal enum class Page { LETTERS, SYMBOLS, PAD }

/**
 * Which keys show. [field] is what the text box is for. [compact] is a phone on its side: the digits row is left
 * out there and the symbols share fewer, longer rows, so the text box stays in view.
 */
internal data class KeyboardLayout(
    val page: Page = Page.LETTERS,
    val shifted: Boolean = false,
    val capsLock: Boolean = false,
    val field: Field = Field(),
    val compact: Boolean = false,
    private val typedSymbol: Boolean = false,
) {
    /** The same list for as long as this layout is up: every press and every redraw reads it. */
    val rows: List<List<Key>> by lazy(LazyThreadSafetyMode.NONE) { if (page == Page.PAD) padRows() else textRows() }

    private fun textRows(): List<List<Key>> {
        val symbols = page == Page.SYMBOLS
        val characters = when {
            symbols && compact -> compactSymbolRows
            symbols -> symbolRows
            shifted || capsLock -> letterRows.map { it.uppercase() }
            else -> letterRows
        }.map(::textKeys).let { rows -> if (symbols) rows else rows.mapIndexed(::hinted) }

        val start = if (symbols) emptyList() else listOf(Key("⇧", KeyAction.SHIFT, WIDE))
        val editingRow = start + characters.last() + Key("⌫", KeyAction.BACKSPACE, WIDE)
        val bottom = listOf(
            Key(if (symbols) "ABC" else "123", KeyAction.SWITCH_PAGE, WIDE),
            Key(field.kind.besideSpace),
            Key(" ", weight = SPACE),
            Key("."),
            Key("↵", KeyAction.ENTER, WIDE),
        )
        val digits = if (compact && !symbols) emptyList() else listOf(textKeys(DIGITS))
        return digits + characters.dropLast(1) + listOf(editingRow, bottom)
    }

    private fun padRows(): List<List<Key>> {
        val (first, second, third) = field.kind.padMarks
        return listOf(
            textKeys("123") + Key("⌫", KeyAction.BACKSPACE),
            textKeys("456") + Key(first),
            textKeys("789") + Key(second),
            listOf(Key("#+=", KeyAction.SWITCH_PAGE), Key("0"), Key(third), Key("↵", KeyAction.ENTER)),
        )
    }

    /** [doubleTap] is true when shift was also the key before this one, a moment ago: that locks capitals. */
    fun after(key: Key, doubleTap: Boolean = false): KeyboardLayout = when (key.action) {
        KeyAction.SHIFT -> when {
            page != Page.LETTERS -> this
            capsLock -> copy(shifted = false, capsLock = false)
            doubleTap -> copy(shifted = true, capsLock = true)
            else -> copy(shifted = !shifted)
        }
        KeyAction.SWITCH_PAGE -> turnedTo(
            when (page) {
                Page.LETTERS -> field.kind.startPage.takeIf { it == Page.PAD } ?: Page.SYMBOLS
                Page.SYMBOLS -> Page.LETTERS
                Page.PAD -> Page.SYMBOLS
            },
        )
        KeyAction.TEXT -> when {
            page != Page.SYMBOLS -> this
            // An apostrophe is inside a word, and a space after a mark starts the next one: both want letters.
            key.label == "'" || (key.label == " " && typedSymbol) -> turnedTo(Page.LETTERS)
            key.label == " " || typedSymbol -> this
            else -> copy(typedSymbol = true)
        }
        KeyAction.ENTER -> if (page == Page.SYMBOLS && field.enter == EnterKey.NEWLINE) turnedTo(Page.LETTERS) else this
        KeyAction.BACKSPACE -> this
    }

    private fun turnedTo(to: Page) = KeyboardLayout(to, field = field, compact = compact)

    companion object {
        private const val WIDE = 1.5f
        private const val SPACE = 4f
        private const val DIGITS = "1234567890"
        private val letterRows = listOf("qwertyuiop", "asdfghjkl", "zxcvbnm")
        private val symbolRows = listOf("@#%&*()-+", "_=$~|[]{}", "!?\"':;/")
        private val compactSymbolRows = listOf("@#%&*()-+_=$~|[]{}", "!?\"':;/")

        private fun textKeys(characters: String) = characters.map { Key(it.toString()) }

        // Where each mark sits is where people already look for it on other phone keyboards.
        private val letterHints = listOf("%\\|=[]<>{}", "@#\$_&-+()", "*\"':;!?")

        private fun hinted(row: Int, keys: List<Key>) = keys.mapIndexed { column, key -> key.copy(hint = letterHints[row][column].toString()) }

        /** The keys a text box opens with. */
        fun opening(field: Field, compact: Boolean) = KeyboardLayout(field.kind.startPage, field = field, compact = compact)
    }
}
