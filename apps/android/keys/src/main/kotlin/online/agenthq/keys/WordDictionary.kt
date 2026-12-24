package online.agenthq.keys

import online.agenthq.lexicon.WordList
import android.content.res.Resources
import android.os.Handler
import android.os.Looper

/**
 * Loads the bundled word lists once, on a background thread, the first time a field wants suggestions.
 * Nothing typed is read here: it only reads the APK's own lists. The thread ends when the load does,
 * and [release] drops the index and discards a load still in flight, so nothing outlives the keyboard.
 */
internal class WordDictionary(private val resources: Resources, private val onReady: () -> Unit) {
    @Volatile private var loaded: WordList? = null
    @Volatile private var released = false
    private var started = false

    /** The word list, or null while it is still loading (the first call starts the load). */
    fun current(): WordList? {
        if (!started && !released) {
            started = true
            Thread({ load() }, "keys-dictionary").apply {
                isDaemon = true
                priority = Thread.MIN_PRIORITY
            }.start()
        }
        return loaded
    }

    fun release() {
        released = true
        loaded = null
    }

    private fun load() {
        val built = runCatching { WordList.load(resources).also { it.completions } }.getOrNull() ?: return
        if (released) return
        loaded = built
        Handler(Looper.getMainLooper()).post { if (!released) onReady() }
    }
}
