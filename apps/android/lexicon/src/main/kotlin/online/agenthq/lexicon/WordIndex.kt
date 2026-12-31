package online.agenthq.lexicon

import java.util.Arrays

/**
 * A bounded edit-distance index over a frequency-ordered word list, in the SymSpell style: every word
 * (cut to its first [PREFIX] letters) is stored under the hash of itself and of each single-letter
 * deletion. A lookup hashes the typed word with up to two letters deleted, so one binary search per
 * variant finds every word within one edit, plus the words that are one or two letters shorter. Each hit
 * is then checked with a real restricted Damerau-Levenshtein distance, so a hash collision costs a
 * wasted comparison and never a wrong answer. Words are lowercase a-z only.
 *
 * Words come in frequency order: the id of a word is its rank, and a lower id is a more common word.
 *
 * Not thread safe: a lookup reuses scratch buffers so it allocates nothing but its result. Use it from
 * one thread (the keyboard's main thread).
 */
class WordIndex(words: List<String>) {
    private val count = words.size
    private val bytes: ByteArray
    private val starts = IntArray(count + 1)
    private val entries: LongArray

    // Scratch, sized once.
    private val typed = ByteArray(MAX_WORD)
    private val seen = IntArray(count)
    private var stamp = 0
    private val rowA = IntArray(MAX_WORD + 1)
    private val rowB = IntArray(MAX_WORD + 1)
    private val rowC = IntArray(MAX_WORD + 1)
    private val bestId = IntArray(KEEP)
    private val bestDistance = IntArray(KEEP)
    private val bestTier = IntArray(KEEP)

    init {
        var total = 0
        for (word in words) total += word.length
        bytes = ByteArray(total)
        var at = 0
        for ((id, word) in words.withIndex()) {
            starts[id] = at
            for (c in word) bytes[at++] = c.code.toByte()
        }
        starts[count] = at

        var size = 0
        for (id in 0 until count) size += 1 + minOf(starts[id + 1] - starts[id], PREFIX)
        val built = LongArray(size)
        var n = 0
        for (id in 0 until count) {
            val start = starts[id]
            val length = starts[id + 1] - start
            built[n++] = entry(hash(bytes, start, length, -1, -1), id)
            for (skip in 0 until minOf(length, PREFIX)) {
                built[n++] = entry(hash(bytes, start, length, skip, -1), id)
            }
        }
        Arrays.sort(built)
        entries = built
    }

    val size: Int get() = count

    /** True when [word] (lowercase a-z) is in the list. */
    fun contains(word: String): Boolean = rankOf(word) >= 0

    /** The word's rank (0 is the most common), or -1 when it is not in the list. */
    fun rankOf(word: String): Int {
        val length = load(word)
        if (length == 0) return -1
        val hash = hash(typed, 0, length, -1, -1)
        var i = lowerBound(hash)
        while (i < entries.size && (entries[i] ushr 32).toInt() == hash) {
            val id = entries[i].toInt()
            if (equalsTyped(id, length)) return id
            i++
        }
        return -1
    }

    fun word(id: Int): String {
        val start = starts[id]
        val length = starts[id + 1] - start
        val chars = CharArray(length)
        for (i in 0 until length) chars[i] = bytes[start + i].toInt().toChar()
        return String(chars)
    }

    /** True when the word [id] is longer than [prefix] and starts with it. */
    internal fun extends(id: Int, prefix: String): Boolean {
        val start = starts[id]
        if (starts[id + 1] - start <= prefix.length) return false
        for (i in prefix.indices) if (bytes[start + i] != prefix[i].code.toByte()) return false
        return true
    }

    /**
     * Up to [limit] (at most [KEEP]) words within [maxDistance] (1 or 2) edits of [word], best first: a
     * smaller edit distance wins, then a dropped or swapped letter over a wrong or extra one, then the more common word. A word that is itself in the
     * list is not excluded, so the caller decides what to do with an exact hit.
     */
    fun lookup(word: String, limit: Int = KEEP, maxDistance: Int = 2): List<Match> {
        val length = load(word)
        if (length == 0) return emptyList()
        val cap = minOf(limit, KEEP)
        stamp++
        if (stamp == Int.MAX_VALUE) {
            Arrays.fill(seen, 0)
            stamp = 1
        }
        val reach = minOf(length, PREFIX)
        // Typed letters deleted: none, one, or two.
        var found = probe(length, -1, -1, maxDistance, cap, 0)
        for (a in 0 until reach) {
            found = probe(length, a, -1, maxDistance, cap, found)
            if (maxDistance >= 2) {
                for (b in a + 1 until reach) found = probe(length, a, b, maxDistance, cap, found)
            }
        }
        if (found == 0) return emptyList()
        return List(found) { Match(word(bestId[it]), bestId[it], bestDistance[it]) }
    }

    /**
     * Every word within [maxDistance] (1 or 2) edits of [word], each once and in no order, for a caller that
     * ranks them its own way. [visit] may read words by rank but must not look any up, which would overwrite the scratch.
     */
    fun near(word: String, maxDistance: Int, visit: (rank: Int, distance: Int) -> Unit) {
        val length = load(word)
        if (length == 0) return
        stamp++
        if (stamp == Int.MAX_VALUE) {
            Arrays.fill(seen, 0)
            stamp = 1
        }
        val reach = minOf(length, PREFIX)
        visitHash(length, -1, -1, maxDistance, visit)
        for (a in 0 until reach) {
            visitHash(length, a, -1, maxDistance, visit)
            if (maxDistance >= 2) {
                for (b in a + 1 until reach) visitHash(length, a, b, maxDistance, visit)
            }
        }
    }

    private inline fun visitHash(length: Int, skipA: Int, skipB: Int, maxDistance: Int, visit: (Int, Int) -> Unit) {
        val hash = hash(typed, 0, length, skipA, skipB)
        var i = lowerBound(hash)
        while (i < entries.size && (entries[i] ushr 32).toInt() == hash) {
            val id = entries[i].toInt()
            i++
            if (seen[id] == stamp) continue
            seen[id] = stamp
            val start = starts[id]
            val candidateLength = starts[id + 1] - start
            if (candidateLength - length > maxDistance || length - candidateLength > maxDistance) continue
            val distance = distance(start, candidateLength, length, maxDistance)
            if (distance <= maxDistance) visit(id, distance)
        }
    }

    private fun probe(length: Int, skipA: Int, skipB: Int, maxDistance: Int, cap: Int, foundSoFar: Int): Int {
        var found = foundSoFar
        val hash = hash(typed, 0, length, skipA, skipB)
        var i = lowerBound(hash)
        while (i < entries.size && (entries[i] ushr 32).toInt() == hash) {
            val id = entries[i].toInt()
            i++
            if (seen[id] == stamp) continue
            seen[id] = stamp
            val start = starts[id]
            val candidateLength = starts[id + 1] - start
            if (candidateLength - length > maxDistance || length - candidateLength > maxDistance) continue
            val distance = distance(start, candidateLength, length, maxDistance)
            if (distance > maxDistance) continue
            found = keep(id, distance, tier(start, candidateLength, length, distance), cap, found)
        }
        return found
    }

    // Among words the same distance away, a dropped letter or a swapped pair (tier 0) comes before a wrong
    // or extra letter (tier 1): those are the commonest slips on a phone keyboard, so "helo" offers
    // "hello" ahead of the more frequent "help".
    private fun tier(start: Int, wordLength: Int, typedLength: Int, distance: Int): Int {
        if (distance != 1) return 1
        if (wordLength > typedLength) return 0
        if (wordLength < typedLength) return 1
        var different = 0
        for (i in 0 until wordLength) if (bytes[start + i] != typed[i]) different++
        return if (different == 2) 0 else 1
    }

    // Insert into the sorted best-list (distance, tier, then id), dropping the worst when full.
    private fun keep(id: Int, distance: Int, tier: Int, cap: Int, found: Int): Int {
        var at = found
        while (at > 0 && comesBefore(distance, tier, id, at - 1)) at--
        if (at >= cap) return found
        val last = if (found < cap) found else cap - 1
        for (j in last downTo at + 1) {
            bestId[j] = bestId[j - 1]
            bestDistance[j] = bestDistance[j - 1]
            bestTier[j] = bestTier[j - 1]
        }
        bestId[at] = id
        bestDistance[at] = distance
        bestTier[at] = tier
        return if (found < cap) found + 1 else found
    }

    private fun comesBefore(distance: Int, tier: Int, id: Int, slot: Int): Boolean {
        if (bestDistance[slot] != distance) return bestDistance[slot] > distance
        if (bestTier[slot] != tier) return bestTier[slot] > tier
        return bestId[slot] > id
    }

    // Restricted Damerau-Levenshtein (adjacent swaps count as one edit) between the word at [start] and
    // the typed scratch, giving up as soon as every cell of a row passes [limit].
    private fun distance(start: Int, wordLength: Int, typedLength: Int, limit: Int): Int {
        var twoBack = rowA
        var previous = rowB
        var current = rowC
        for (j in 0..typedLength) previous[j] = j
        var previousMin = 0
        for (i in 1..wordLength) {
            current[0] = i
            var rowMin = i
            val wc = bytes[start + i - 1]
            for (j in 1..typedLength) {
                val tc = typed[j - 1]
                val cost = if (wc == tc) 0 else 1
                var d = minOf(previous[j] + 1, current[j - 1] + 1, previous[j - 1] + cost)
                if (i > 1 && j > 1 && wc == typed[j - 2] && bytes[start + i - 2] == tc) {
                    d = minOf(d, twoBack[j - 2] + 1)
                }
                current[j] = d
                if (d < rowMin) rowMin = d
            }
            // Two rows, because a swap reaches back two rows.
            if (rowMin > limit && previousMin > limit) return limit + 1
            previousMin = rowMin
            val recycled = twoBack
            twoBack = previous
            previous = current
            current = recycled
        }
        return previous[typedLength]
    }

    // Copy a lowercase a-z word into the scratch. Returns its length, or 0 when it cannot be looked up.
    private fun load(word: String): Int {
        val length = word.length
        if (length == 0 || length > MAX_WORD) return 0
        for (i in 0 until length) {
            val c = word[i]
            if (c !in 'a'..'z') return 0
            typed[i] = c.code.toByte()
        }
        return length
    }

    private fun equalsTyped(id: Int, length: Int): Boolean {
        val start = starts[id]
        if (starts[id + 1] - start != length) return false
        for (i in 0 until length) if (bytes[start + i] != typed[i]) return false
        return true
    }

    private fun lowerBound(hash: Int): Int {
        val key = hash.toLong() shl 32
        var lo = 0
        var hi = entries.size
        while (lo < hi) {
            val mid = (lo + hi) ushr 1
            // Entries sort as signed longs; the key is the hash in the high half and id 0 in the low.
            if (entries[mid] < key) lo = mid + 1 else hi = mid
        }
        return lo
    }

    data class Match(val word: String, val rank: Int, val distance: Int)

    companion object {
        const val PREFIX = 7
        const val MAX_WORD = 40
        const val KEEP = 8

        private fun entry(hash: Int, id: Int): Long = (hash.toLong() shl 32) or (id.toLong() and 0xFFFFFFFFL)

        // FNV-1a over the first PREFIX letters, leaving out up to two positions.
        private fun hash(source: ByteArray, start: Int, length: Int, skipA: Int, skipB: Int): Int {
            var h = -0x7ee3623b
            val end = minOf(length, PREFIX)
            for (i in 0 until end) {
                if (i == skipA || i == skipB) continue
                h = (h xor source[start + i].toInt()) * 0x01000193
            }
            // The kept length keeps "ab" and "abc" with its last letter cut apart.
            return (h xor (end - (if (skipA >= 0) 1 else 0) - (if (skipB >= 0) 1 else 0))) * 0x01000193
        }
    }
}
