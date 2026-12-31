package online.agenthq.keys

import online.agenthq.lexicon.WordList
import android.content.res.Resources
import android.os.Handler
import android.os.Looper
import android.os.Process

/**
 * Loads the bundled word lists once, on a background thread, the first time a field wants suggestions.
 * Nothing typed is read here: it only reads the APK's own lists. The thread ends when the load does,
 * and [release] drops the index and discards a load still in flight, so nothing outlives the keyboard.
 */
internal class WordDictionary(private val resources: Resources, private val onReady: () -> Unit) {
    @Volatile private var loaded: WordList? = null
    /** What else it knows of English. Empty until the word list is in, and should the tables not be readable. */
    @Volatile var english: English = English.None
        private set
    @Volatile private var released = false
    private var started = false

    /** The word list, or null while it is still loading (the first call starts the load). */
    fun current(): WordList? {
        if (!started && !released) {
            started = true
            Thread({ load() }, "keys-dictionary").apply { isDaemon = true }.start()
        }
        return loaded
    }

    fun release() {
        released = true
        loaded = null
        english = English.None
    }

    private fun load() {
        // A little below the keys, but not in the background group, where the list takes many times as long to
        // be ready for the same work.
        Process.setThreadPriority(Process.THREAD_PRIORITY_LESS_FAVORABLE)
        val built = runCatching { WordList.load(resources).also { it.completions } }.getOrNull() ?: return
        val more = English(
            runCatching { resources.openRawResource(R.raw.pairs_en).use(WordPairs::read) }.getOrDefault(WordPairs.None),
            runCatching { resources.openRawResource(R.raw.rare_en).use(RareWords::read) }.getOrDefault(RareWords.None),
        )
        if (released) return
        english = more
        loaded = built
        Handler(Looper.getMainLooper()).post { if (!released) onReady() }
    }
}
