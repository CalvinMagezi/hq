package online.agenthq.lexicon

import android.content.res.Resources
import java.util.BitSet

/**
 * The words both apps know: [english] in order of how common they are, then [extra] ones that list lacks (places
 * and everyday words from here, chat and work words). An extra word is known and offered, but it ranks as the
 * rarest, so nothing is ever changed into one unasked. An extra written with capitals says how the word is
 * written, also when English has it: "kampala" is offered as "Kampala".
 */
class WordList(english: List<String>, extra: List<String> = emptyList()) {
    private val written = extra.filter { word -> word.any { it.isUpperCase() } }.associateBy { it.lowercase() }
    private val kept = BitSet()

    val index: WordIndex

    init {
        val lower = extra.map { it.lowercase() }
        // Looked for among the few extra words, so that no set of every English word is built and thrown away.
        val added = LinkedHashSet(lower)
        english.forEach(added::remove)
        index = WordIndex(english + added)
        lower.forEach { kept.set(index.rankOf(it)) }
    }

    /** Made only for the app that offers longer words. */
    val completions: Completions by lazy { Completions(index, kept) }

    /** [word], lower case, as it should be written. */
    fun written(word: String): String = written[word] ?: word

    companion object {
        /** Reads the bundled lists. It takes a moment: not for the main thread. */
        fun load(resources: Resources) = WordList(read(resources, R.raw.words_en), read(resources, R.raw.words_extra))

        private fun read(resources: Resources, id: Int): List<String> =
            resources.openRawResource(id).bufferedReader().useLines { lines -> lines.filter { it.isNotEmpty() }.toList() }
    }
}
