package online.agenthq.lexicon

/**
 * The owner's own words: names and project words the English list does not have, learned from what they send and from the names
 * HQ already shows (topics, chats, contacts). It holds only what is needed to offer a fix: a word and how often it was used, and
 * which offers were turned down. Not thread safe: use it from one thread.
 */
class WordMemory(private val english: () -> WordIndex) {
    private val used = LinkedHashMap<String, Int>()
    private val shown = mutableMapOf<String, List<String>>()
    private val turnedDown = LinkedHashSet<String>()

    /** Words in something the owner sent. Two uses make a word theirs, so one typing slip is not offered back. False when none were. */
    fun learn(text: String): Boolean {
        val own = ownWords(text)
        for (word in own) {
            used[word] = (used.remove(word) ?: 0) + 1
        }
        while (used.size > MAX_WORDS) used.remove(used.keys.first())
        return own.isNotEmpty()
    }

    /** The names one [source] shows now. They replace what that source said before, and count at once. False when they are the same. */
    fun given(source: String, names: Collection<String>): Boolean {
        // Sorted out only when asked for, so showing names never loads the word list.
        val now = names.toList()
        return shown.put(source, now) != now
    }

    /** The owner said [option] was not what "[heard]" meant. */
    fun reject(heard: String, option: String) {
        turnedDown += "${heard.lowercase()}\t${option.lowercase()}"
        while (turnedDown.size > MAX_REJECTED) turnedDown.remove(turnedDown.first())
    }

    fun names(): Set<String> = LinkedHashSet<String>().apply {
        shown.values.forEach { source -> source.forEach { addAll(ownWords(it)) } }
        used.forEach { (word, times) -> if (times >= USES) add(word) }
    }

    fun rejected(): Set<String> = turnedDown

    /** What to keep between runs. What the sources show is not kept: they say it again. */
    fun save(): String = buildString {
        used.forEach { (word, times) -> append("w\t").append(word).append('\t').append(times).append('\n') }
        turnedDown.forEach { append("r\t").append(it).append('\n') }
    }

    fun load(saved: String) {
        for (line in saved.lineSequence()) {
            val parts = line.split('\t')
            if (parts.size != 3) continue
            when (parts[0]) {
                "w" -> parts[2].toIntOrNull()?.let { used[parts[1]] = it }
                "r" -> turnedDown += "${parts[1]}\t${parts[2]}"
            }
        }
    }

    /** The words of [text] that the English list does not know, or knows as rare, written as the owner wrote them. */
    private fun ownWords(text: String): List<String> = WORD.findAll(text).map { it.value.trim('\'') }
        .filter { it.length in WordFixer.MIN_LENGTH..MAX_LENGTH && '\'' !in it }
        .filter { val rank = english().rankOf(it.lowercase()); rank < 0 || rank >= RARE }
        .toList()

    companion object {
        /** Words ranked below this in the English list are ordinary ones, never anyone's own. */
        const val RARE = 20_000
        const val USES = 2
        const val MAX_WORDS = 3_000
        const val MAX_REJECTED = 500
        private const val MAX_LENGTH = 30
        // A run of letters with digits or other marks around it is part of a link, a path or a key, not a word.
        private val WORD = Regex("""(?<![\p{L}\p{N}_./@\\-])[\p{L}']+(?![\p{L}\p{N}_/@\\]|:/|[.\-][\p{L}\p{N}])""")
    }
}
