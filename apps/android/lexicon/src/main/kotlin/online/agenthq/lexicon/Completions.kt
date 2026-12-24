package online.agenthq.lexicon

import java.util.Arrays
import java.util.BitSet

/**
 * Words of [index] that start with what has been typed so far, most common first. Words past the common ones are
 * left out unless they are among [kept]. It holds one packed number per word and no text, so it costs a third of a
 * megabyte and not three.
 */
class Completions(private val index: WordIndex, private val kept: BitSet = BitSet()) {
    // The first PACKED letters, five bits each, with the word's id below them: sorted, a prefix is one run.
    private val sorted = LongArray(index.size) { id -> (pack(index.word(id)) shl ID_BITS) or id.toLong() }.also { Arrays.sort(it) }

    /** Up to [limit] words longer than [prefix] that start with it, leaving out the rarest. */
    fun of(prefix: String, limit: Int): List<String> {
        if (prefix.length !in MIN_PREFIX..WordIndex.MAX_WORD || prefix.any { it !in 'a'..'z' }) return emptyList()
        val packed = pack(prefix)
        val end = (packed + (1L shl LETTER_BITS * (PACKED - minOf(prefix.length, PACKED)))) shl ID_BITS
        val best = IntArray(limit) { Int.MAX_VALUE }
        var at = Arrays.binarySearch(sorted, packed shl ID_BITS).let { if (it < 0) -it - 1 else it }
        while (at < sorted.size && sorted[at] < end) {
            var id = (sorted[at++] and ID_MASK).toInt()
            if ((id >= COMMON && !kept[id]) || id >= best.last() || !index.extends(id, prefix)) continue
            for (i in best.indices) if (id < best[i]) id = best[i].also { best[i] = id }
        }
        return best.filter { it != Int.MAX_VALUE }.map(index::word)
    }

    private companion object {
        const val MIN_PREFIX = 2
        const val COMMON = 20_000
        const val PACKED = 8
        const val LETTER_BITS = 5
        const val ID_BITS = 20
        const val ID_MASK = (1L shl ID_BITS) - 1

        /** Letters are 1 to 26 and nothing is 0, so a word sorts before the longer ones it begins. */
        fun pack(word: String): Long {
            var packed = 0L
            for (i in 0 until PACKED) packed = (packed shl LETTER_BITS) or if (i < word.length) (word[i] - 'a' + 1L) else 0L
            return packed
        }
    }
}
