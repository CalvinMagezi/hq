package online.agenthq.keys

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

/** True when a second space right after a word, or what closes one, should become a full stop. [before] ends at the cursor. */
internal fun endsSentenceOnSecondSpace(before: CharSequence): Boolean =
    before.length >= 2 && before[before.length - 1] == ' ' && before[before.length - 2].let { it.isLetterOrDigit() || it in ")]\"'%" }
