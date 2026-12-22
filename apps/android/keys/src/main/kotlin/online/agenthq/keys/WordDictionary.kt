package online.agenthq.keys

import online.agenthq.lexicon.WordIndex
import android.content.res.Resources
import android.os.Handler
import android.os.Looper

/**
 * Loads the bundled word list once, on a background thread, the first time a field wants suggestions.
 * Nothing typed is read here: it only reads the APK's own word list. The thread ends when the load does,
 * and [release] drops the index and discards a load still in flight, so nothing outlives the keyboard.
 */
internal class WordDictionary(private val resources: Resources, private val onReady: () -> Unit) {
    @Volatile private var index: WordIndex? = null
    @Volatile private var released = false
    private var started = false

    /** The index, or null while it is still loading (the first call starts the load). */
    fun current(): WordIndex? {
        if (!started && !released) {
            started = true
            Thread({ load() }, "keys-dictionary").apply {
                isDaemon = true
                priority = Thread.MIN_PRIORITY
            }.start()
        }
        return index
    }

    fun release() {
        released = true
        index = null
    }

    private fun load() {
        val words = try {
            resources.openRawResource(online.agenthq.lexicon.R.raw.words_en).bufferedReader().useLines { lines ->
                lines.filter { it.isNotEmpty() }.toList()
            }
        } catch (_: Exception) {
            return
        }
        if (released) return
        val built = WordIndex(words)
        if (released) return
        index = built
        Handler(Looper.getMainLooper()).post { if (!released) onReady() }
    }
}
