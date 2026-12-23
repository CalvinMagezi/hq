package online.agenthq.keys

/**
 * Words that start with what has been typed so far, most common first. [words] is in frequency order, as
 * the bundled list is, so a word's place in it is its rank.
 */
internal class Completions(private val words: List<String>) {
    private val sorted: IntArray = words.indices.sortedBy { words[it] }.toIntArray()

    /** Up to [limit] words longer than [prefix] that start with it, leaving out the rarest. */
    fun of(prefix: String, limit: Int): List<String> {
        if (prefix.length < MIN_PREFIX) return emptyList()
        var low = 0
        var high = sorted.size
        while (low < high) {
            val mid = (low + high) ushr 1
            if (words[sorted[mid]] < prefix) low = mid + 1 else high = mid
        }
        val best = IntArray(limit) { Int.MAX_VALUE }
        var at = low
        while (at < sorted.size && words[sorted[at]].startsWith(prefix)) {
            var rank = sorted[at++]
            if (rank >= COMMON || words[rank].length == prefix.length) continue
            for (i in best.indices) {
                if (rank < best[i]) rank = best[i].also { best[i] = rank }
            }
        }
        return best.filter { it != Int.MAX_VALUE }.map { words[it] }
    }

    private companion object {
        const val MIN_PREFIX = 2
        const val COMMON = 20_000
    }
}
