package online.agenthq.keys

/**
 * What the keyboard has picked up from typing: words of one's own, and which word tends to follow which.
 * Plain counts, no model. A word counts as one's own after two uses, or at once when a correction of it is
 * taken back. Only ordinary fields are learned from (the caller sees to that), and only letters, so nothing
 * with a digit or a mark in it is ever held. [save] and [load] are the whole of what reaches storage.
 */
internal class Personal(private val inDictionary: (String) -> Boolean) {
    private class Word(var shown: String, var uses: Int)

    // Both in order of last use, so the longest unused goes first when full.
    private val words = LinkedHashMap<String, Word>()
    private val pairs = LinkedHashMap<Pair<String, String>, Int>()
    private val followers = HashMap<String, HashMap<String, Int>>()
    private val kept = LinkedHashSet<String>()

    /** There is something here that has not been saved. */
    var changed = false
        private set

    /** True for a word of one's own: it is left alone, however unlike English it is. */
    fun knows(word: String): Boolean = (words[word.lowercase()]?.uses ?: 0) >= OWN_AFTER

    /** True when a correction of [word] was taken back, or it was picked as typed: it is meant, whatever the lists say. */
    fun meant(word: String): Boolean = word.lowercase() in kept

    /**
     * [word] was finished, after [previous] in the same sentence. [midSentence] says its capitals were meant;
     * at the start of a sentence they are only the sentence's.
     */
    fun learn(previous: String?, word: String, midSentence: Boolean) {
        val key = word.lowercase()
        if (!learnable(key)) return
        if (!inDictionary(key)) count(key, word, midSentence, 1)
        val before = previous?.lowercase() ?: return
        // A pair is only kept between real words, so a slip is never suggested back.
        if ((inDictionary(key) || knows(key)) && learnable(before) && (inDictionary(before) || knows(before))) follow(before, key, 1)
    }

    /** A correction of [word] was taken back: it was meant. */
    fun keep(word: String, midSentence: Boolean) {
        val key = word.lowercase()
        if (!learnable(key)) return
        kept.add(key)
        if (kept.size > MAX_WORDS) kept.remove(kept.first())
        count(key, word, midSentence, OWN_AFTER)
    }

    /** What has followed [previous] at least twice, most often first. */
    fun next(previous: String, limit: Int): List<String> = followers[previous.lowercase()].orEmpty()
        .entries.filter { it.value >= OWN_AFTER }.sortedByDescending { it.value }.take(limit).map { shown(it.key) }

    /** One's own words that start with [prefix], most used first. */
    fun completions(prefix: String, limit: Int): List<String> {
        if (prefix.length < 2) return emptyList()
        val start = prefix.lowercase()
        return words.entries.filter { it.value.uses >= OWN_AFTER && it.key.length > start.length && it.key.startsWith(start) }
            .sortedByDescending { it.value.uses }.take(limit).map { it.value.shown }
    }

    fun forget() {
        words.clear()
        pairs.clear()
        followers.clear()
        kept.clear()
    }

    private fun shown(key: String) = words[key]?.shown ?: if (key == "i") "I" else key

    private fun learnable(word: String) = word.length <= MAX_LENGTH && word.all { it in 'a'..'z' || it == '\'' } &&
        word.any { it != '\'' } && (word.length > 1 || word == "a" || word == "i")

    private fun count(key: String, typed: String, midSentence: Boolean, uses: Int) {
        val entry = words.remove(key) ?: Word(key, 0)
        entry.uses += uses
        if (midSentence) entry.shown = typed
        words[key] = entry
        changed = true
        if (words.size > MAX_WORDS) words.remove(words.keys.first())
    }

    private fun follow(before: String, after: String, times: Int) {
        val pair = before to after
        val total = (pairs.remove(pair) ?: 0) + times
        pairs[pair] = total
        changed = true
        followers.getOrPut(before) { HashMap() }[after] = total
        if (pairs.size > MAX_PAIRS) {
            val oldest = pairs.keys.first()
            pairs.remove(oldest)
            followers[oldest.first]?.remove(oldest.second)
        }
    }

    fun save(): String = buildString {
        changed = false
        for ((key, word) in words) append("w ").append(key).append(' ').append(word.shown).append(' ').append(word.uses).append('\n')
        for ((pair, times) in pairs) append("p ").append(pair.first).append(' ').append(pair.second).append(' ').append(times).append('\n')
        for (word in kept) append("k ").append(word).append('\n')
    }

    fun load(saved: String) {
        forget()
        for (line in saved.lineSequence()) {
            val parts = line.split(' ')
            if (parts.size == 2 && parts[0] == "k") kept.add(parts[1])
            if (parts.size != 4) continue
            val number = parts[3].toIntOrNull() ?: continue
            if (parts[0] == "w") words[parts[1]] = Word(parts[2], number)
            if (parts[0] == "p") follow(parts[1], parts[2], number)
        }
        changed = false
    }

    private companion object {
        const val OWN_AFTER = 2
        const val MAX_WORDS = 2_000
        const val MAX_PAIRS = 4_000
        const val MAX_LENGTH = 30
    }
}

private fun isWordChar(c: Char) = c.isLetter() || c == '\''

/**
 * The word finished just before the one that starts at the end of [before], when only a space divides them.
 * Null across a full stop, a line break or any other mark, and when what is there is not a plain word.
 */
internal fun previousWord(before: CharSequence): String? {
    var end = before.length
    if (end == 0 || before[end - 1] != ' ') return null
    end--
    var start = end
    while (start > 0 && isWordChar(before[start - 1])) start--
    if (start == end) return null
    if (start > 0 && !before[start - 1].isWhitespace()) return null
    return before.substring(start, end)
}

/** The word that ends [before], with its apostrophes, and where it starts. Null when the cursor is not after one. */
internal fun lastWord(before: CharSequence): Pair<String, Int>? {
    var start = before.length
    while (start > 0 && isWordChar(before[start - 1])) start--
    if (start == before.length || (start > 0 && !before[start - 1].isWhitespace())) return null
    return before.substring(start) to start
}
