package online.agenthq.keys

internal enum class KeyAction { TEXT, SHIFT, SWITCH_PAGE, BACKSPACE, ENTER, HIDE }

internal data class Key(
    val label: String,
    val action: KeyAction = KeyAction.TEXT,
    val weight: Float = 1f,
)

internal data class KeyboardLayout(val symbols: Boolean = false, val shifted: Boolean = false) {
    fun rows(): List<List<Key>> {
        val characters = when {
            symbols -> symbolRows
            shifted -> letterRows.map { it.uppercase() }
            else -> letterRows
        }.map { row -> row.map { Key(it.toString()) } }

        val start = if (symbols) emptyList() else listOf(Key("⇧", KeyAction.SHIFT, WideKey))
        val editingRow = start + characters.last() + Key("⌫", KeyAction.BACKSPACE, WideKey)
        val bottom = listOf(
            Key(if (symbols) "ABC" else "123", KeyAction.SWITCH_PAGE, WideKey),
            Key(","),
            Key(" ", weight = SpaceKey),
            Key("."),
            Key("↵", KeyAction.ENTER, WideKey),
            Key("⌄", KeyAction.HIDE, WideKey),
        )
        return listOf(digits.map { Key(it.toString()) }) + characters.dropLast(1) + listOf(editingRow, bottom)
    }

    fun after(key: Key): KeyboardLayout = when (key.action) {
        KeyAction.SHIFT -> if (symbols) this else copy(shifted = !shifted)
        KeyAction.SWITCH_PAGE -> KeyboardLayout(symbols = !symbols)
        KeyAction.TEXT, KeyAction.BACKSPACE, KeyAction.ENTER, KeyAction.HIDE -> this
    }

    private companion object {
        const val WideKey = 1.5f
        const val SpaceKey = 3f
        val letterRows = listOf("qwertyuiop", "asdfghjkl", "zxcvbnm")
        const val digits = "1234567890"
        val symbolRows = listOf("@#%&*()-+", "_=$~|[]{}", "!?\"':;/")
    }
}
