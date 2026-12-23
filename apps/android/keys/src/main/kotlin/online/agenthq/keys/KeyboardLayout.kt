package online.agenthq.keys

internal enum class KeyAction { TEXT, SHIFT, SWITCH_PAGE, BACKSPACE, ENTER }

internal data class Key(
    val label: String,
    val action: KeyAction = KeyAction.TEXT,
    val weight: Float = 1f,
)

internal data class KeyboardLayout(val symbols: Boolean = false, val shifted: Boolean = false, val capsLock: Boolean = false) {
    fun rows(): List<List<Key>> {
        val characters = when {
            symbols -> symbolRows
            shifted || capsLock -> letterRows.map { it.uppercase() }
            else -> letterRows
        }.map { row -> row.map { Key(it.toString()) } }

        val start = if (symbols) emptyList() else listOf(Key(if (capsLock) "⇪" else "⇧", KeyAction.SHIFT, WideKey))
        val editingRow = start + characters.last() + Key("⌫", KeyAction.BACKSPACE, WideKey)
        val bottom = listOf(
            Key(if (symbols) "ABC" else "123", KeyAction.SWITCH_PAGE, WideKey),
            Key(","),
            Key(" ", weight = SpaceKey),
            Key("."),
            Key("↵", KeyAction.ENTER, WideKey),
        )
        return listOf(digits.map { Key(it.toString()) }) + characters.dropLast(1) + listOf(editingRow, bottom)
    }

    /** [doubleTap] is true when shift was also the key before this one, a moment ago: that locks capitals. */
    fun after(key: Key, doubleTap: Boolean = false): KeyboardLayout = when (key.action) {
        KeyAction.SHIFT -> when {
            symbols -> this
            capsLock -> copy(shifted = false, capsLock = false)
            doubleTap -> copy(shifted = true, capsLock = true)
            else -> copy(shifted = !shifted)
        }
        KeyAction.SWITCH_PAGE -> KeyboardLayout(symbols = !symbols)
        KeyAction.TEXT, KeyAction.BACKSPACE, KeyAction.ENTER -> this
    }

    private companion object {
        const val WideKey = 1.5f
        const val SpaceKey = 4f
        val letterRows = listOf("qwertyuiop", "asdfghjkl", "zxcvbnm")
        const val digits = "1234567890"
        val symbolRows = listOf("@#%&*()-+", "_=$~|[]{}", "!?\"':;/")
    }
}
