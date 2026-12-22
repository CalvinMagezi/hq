package online.agenthq.keys

import kotlin.math.abs

/** Where the letter keys sit, to tell a finger that missed by one key from a wrong letter. */
private val PLACES: Map<Char, Pair<Float, Int>> = buildMap {
    "qwertyuiop".forEachIndexed { i, c -> put(c, i.toFloat() to 0) }
    // Nine keys share the width of ten, and the bottom row starts after the shift key.
    "asdfghjkl".forEachIndexed { i, c -> put(c, (i + 0.5f) * 10f / 9f - 0.5f to 1) }
    "zxcvbnm".forEachIndexed { i, c -> put(c, i + 1.5f to 2) }
}

internal fun neighbourKeys(a: Char, b: Char): Boolean {
    val (ax, ay) = PLACES[a] ?: return false
    val (bx, by) = PLACES[b] ?: return false
    return a != b && abs(ay - by) <= 1 && abs(ax - bx) <= 1.2f
}

/**
 * How likely a thumb is to type [typed] when it meant [word], for words one edit apart. 0: two letters
 * swapped or one left out. 1: a neighbouring key instead of the right one, or as well as it. 2: anything else.
 */
internal fun slip(typed: String, word: String): Int {
    if (word.length > typed.length) return 0
    if (word.length == typed.length) {
        val at = typed.indices.filter { typed[it] != word[it] }
        if (at.size == 2) return 0
        val i = at.singleOrNull() ?: return 2
        return if (neighbourKeys(typed[i], word[i])) 1 else 2
    }
    var i = 0
    while (i < word.length && typed[i] == word[i]) i++
    val extra = typed[i]
    val beside = listOfNotNull(typed.getOrNull(i - 1), typed.getOrNull(i + 1))
    return if (beside.any { it == extra || neighbourKeys(it, extra) }) 1 else 2
}
