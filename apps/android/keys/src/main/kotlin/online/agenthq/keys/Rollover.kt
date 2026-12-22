package online.agenthq.keys

/** Where a key sits. A press is remembered by place, so it types what that place shows when it lands. */
internal data class KeyPosition(val row: Int, val column: Int)

/**
 * Order of overlapping presses. A key types when its finger lifts, or as soon as the next key is touched,
 * so two thumbs that overlap type in the order they touched and no letter waits for a slow thumb.
 */
internal class Rollover(private val commit: (KeyPosition) -> Unit) {
    private var pending: KeyPosition? = null

    fun down(key: KeyPosition) {
        flush()
        pending = key
    }

    /** The finger on [key] lifted. Types it unless a later touch already did. */
    fun up(key: KeyPosition) {
        if (pending == key) flush()
    }

    /** The touch on [key] was taken away, so it types nothing. */
    fun cancel(key: KeyPosition) {
        if (pending == key) pending = null
    }

    fun flush() {
        val key = pending ?: return
        pending = null
        commit(key)
    }
}

/** How long to wait before the next delete while backspace is held, and whether it takes a whole word. */
internal data class Repeat(val delayMs: Long, val wholeWord: Boolean)

/** [count] is how many deletes have happened so far, counting the one made on touch. */
internal fun backspaceRepeat(count: Int): Repeat = when {
    count <= 1 -> Repeat(400, wholeWord = false)
    count <= 24 -> Repeat(55, wholeWord = false)
    else -> Repeat(160, wholeWord = true)
}

/** How many characters a whole-word delete takes from [before]: trailing spaces and the word in front of them. */
internal fun wordDeleteLength(before: CharSequence): Int {
    var i = before.length
    while (i > 0 && before[i - 1].isWhitespace()) i--
    while (i > 0 && !before[i - 1].isWhitespace()) i--
    return before.length - i
}

/** True when a second space right after a word should become a full stop. [before] ends at the cursor. */
internal fun endsSentenceOnSecondSpace(before: CharSequence): Boolean =
    before.length >= 2 && before[before.length - 1] == ' ' && before[before.length - 2].isLetterOrDigit()
