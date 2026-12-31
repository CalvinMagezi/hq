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

private fun sameRow(a: Char, b: Char) = PLACES[a]?.second == PLACES[b]?.second

private const val VOWELS = "aeiou"

/**
 * How unlikely each kind of mistake is, in natural-log units: 0 is typing the right letter. A thumb misses to the
 * side more than up or down, skips a letter or swaps two more often than it hits one across the board, and a
 * speller mixes up vowels.
 */
internal object Cost {
    const val SIDE = 2.4f
    const val DIAGONAL = 3.6f
    const val VOWEL = 5.0f
    const val FAR = 10.0f
    const val SWAP = 2.0f
    const val OMIT = 2.8f
    const val OMIT_DOUBLE = 1.2f
    const val EXTRA_BESIDE = 3.0f
    const val EXTRA = 8.8f

    fun instead(typed: Char, meant: Char): Float = when {
        typed == meant -> 0f
        neighbourKeys(typed, meant) -> if (sameRow(typed, meant)) SIDE else DIAGONAL
        typed in VOWELS && meant in VOWELS -> VOWEL
        else -> FAR
    }
}

private const val MAX = 42

/** Works out how unlikely it is to type one word when another was meant. Not thread safe: it reuses its rows. */
internal class TypingCost {
    private val rows = Array(MAX) { FloatArray(MAX) }

    /** The cheapest way from [word], as meant, to [typed]. Both are lowercase. */
    fun of(typed: String, word: String): Float {
        val n = typed.length
        val m = word.length
        if (n >= MAX || m >= MAX) return Float.MAX_VALUE
        rows[0][0] = 0f
        for (j in 1..n) rows[0][j] = rows[0][j - 1] + extra(typed, j - 1)
        for (i in 1..m) {
            val meant = word[i - 1]
            val left = omit(word, i - 1)
            rows[i][0] = rows[i - 1][0] + left
            for (j in 1..n) {
                val hit = typed[j - 1]
                var best = minOf(
                    rows[i - 1][j - 1] + Cost.instead(hit, meant),
                    rows[i - 1][j] + left,
                    rows[i][j - 1] + extra(typed, j - 1),
                )
                if (i > 1 && j > 1 && meant != hit && meant == typed[j - 2] && word[i - 2] == hit) {
                    best = minOf(best, rows[i - 2][j - 2] + Cost.SWAP)
                }
                rows[i][j] = best
            }
        }
        return rows[m][n]
    }

    private fun omit(word: String, at: Int): Float {
        val c = word[at]
        val doubled = word.getOrNull(at - 1) == c || word.getOrNull(at + 1) == c
        return if (doubled) Cost.OMIT_DOUBLE else Cost.OMIT
    }

    // A letter too many is likeliest when the thumb brushed the key next to the one before or after it.
    private fun extra(typed: String, at: Int): Float {
        val c = typed[at]
        val before = typed.getOrNull(at - 1)
        val after = typed.getOrNull(at + 1)
        val brushed = (before != null && (before == c || neighbourKeys(before, c))) || (after != null && (after == c || neighbourKeys(after, c)))
        return if (brushed) Cost.EXTRA_BESIDE else Cost.EXTRA
    }
}
