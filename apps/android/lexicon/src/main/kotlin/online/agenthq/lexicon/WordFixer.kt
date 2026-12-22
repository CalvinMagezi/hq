package online.agenthq.lexicon

/** A word, or two, that may have been misheard: the text from [start] to [end] is [heard], and [options] are what was more likely said. */
data class WordFix(val start: Int, val end: Int, val heard: String, val options: List<String>) {
    /**
     * Where this fix stands in [text] now. The words around it may have been edited since it was found, so it moves to the nearest
     * place the heard words still are, whole. Null when they are gone.
     */
    fun placeIn(text: String): WordFix? {
        var best = -1
        var at = text.indexOf(heard)
        while (at >= 0) {
            val whole = text.getOrNull(at - 1)?.isLetterOrDigit() != true && text.getOrNull(at + heard.length)?.isLetterOrDigit() != true
            if (whole && (best < 0 || kotlin.math.abs(at - start) < kotlin.math.abs(best - start))) best = at
            at = text.indexOf(heard, at + 1)
        }
        return if (best < 0) null else copy(start = best, end = best + heard.length)
    }
}

/**
 * Finds misheard words in dictated text and offers what the owner more likely said, from their own [names] (people, projects,
 * places) first and the English list second. It only offers: nothing is changed here.
 *
 * [names] are written as they should appear. [rejected] holds "heard\toption" pairs, lower case, that the owner turned down.
 * Not thread safe, like [WordIndex]: use it from one thread.
 */
class WordFixer(private val english: WordIndex, names: Collection<String>, private val rejected: Set<String> = emptySet()) {
    private val byLower: Map<String, String> = names.associateBy { it.lowercase() }
    private val bySound: Map<String, List<String>> = names.groupBy { soundKey(it) }

    fun fixes(text: String): List<WordFix> {
        val words = WORD.findAll(text).toList()
        val found = mutableListOf<WordFix>()
        var i = 0
        while (i < words.size && found.size < MAX_FIXES) {
            val pair = words.getOrNull(i + 1)?.let { next -> splitName(text, words[i], next) }
            if (pair != null) {
                found += pair
                i += 2
                continue
            }
            single(words[i])?.let { found += it }
            i++
        }
        return found
    }

    /** A name the recogniser wrote as two words: "marlo wick" for "Marlowick". */
    private fun splitName(text: String, first: MatchResult, second: MatchResult): WordFix? {
        if (text.substring(first.range.last + 1, second.range.first) != " ") return null
        val a = first.value.lowercase()
        val b = second.value.lowercase()
        // Two words that are each already one of the names are meant as they are.
        if (a in byLower || b in byLower || '\'' in a || '\'' in b) return null
        val joined = a + b
        val options = listOfNotNull(byLower[joined]).ifEmpty {
            // Only when one of the two is not an everyday word, or short words would pair up into names all the time.
            if (everyday(a) && everyday(b)) emptyList() else soundsLike(joined, reach = 2)
        }
        return fix(first.range.first, second.range.last + 1, text, options)
    }

    private fun single(word: MatchResult): WordFix? {
        val heard = word.value
        val lower = heard.lowercase()
        if (lower.length < MIN_LENGTH || '\'' in lower || lower in byLower || everyday(lower)) return null
        val rank = english.rankOf(lower)
        var options = soundsLike(lower, reach = maxOf(2, lower.length / 3))
        // Not a word at all, and not a name in the middle of a sentence: the list may know what was meant.
        if (options.isEmpty() && rank < 0 && lower.length >= 4 && heard == lower) {
            options = english.lookup(lower, limit = 2, maxDistance = 1).map { it.word }
        }
        return fix(word.range.first, word.range.last + 1, word.value, options, whole = false)
    }

    private fun everyday(lower: String): Boolean = english.rankOf(lower) in 0 until EVERYDAY

    private fun soundsLike(lower: String, reach: Int): List<String> =
        bySound[soundKey(lower)].orEmpty().filter { distance(lower, it.lowercase()) <= reach }.sortedBy { distance(lower, it.lowercase()) }

    private fun fix(start: Int, end: Int, source: String, options: List<String>, whole: Boolean = true): WordFix? {
        val heard = if (whole) source.substring(start, end) else source
        val kept = options.filter { "${heard.lowercase()}\t${it.lowercase()}" !in rejected && it != heard }.take(MAX_OPTIONS)
        return if (kept.isEmpty()) null else WordFix(start, end, heard, kept)
    }

    companion object {
        /** Words ranked above this are never second-guessed. */
        const val EVERYDAY = 3_000
        const val MIN_LENGTH = 3
        const val MAX_OPTIONS = 2
        const val MAX_FIXES = 4
        private val WORD = Regex("""[\p{L}']+""")

        /** Edits (insert, delete, change, swap) between two words. */
        fun distance(a: String, b: String): Int {
            var two = IntArray(b.length + 1)
            var one = IntArray(b.length + 1) { it }
            for (i in 1..a.length) {
                val row = IntArray(b.length + 1)
                row[0] = i
                for (j in 1..b.length) {
                    var d = minOf(one[j] + 1, row[j - 1] + 1, one[j - 1] + if (a[i - 1] == b[j - 1]) 0 else 1)
                    if (i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1]) d = minOf(d, two[j - 2] + 1)
                    row[j] = d
                }
                two = one
                one = row
            }
            return one[b.length]
        }
    }
}
