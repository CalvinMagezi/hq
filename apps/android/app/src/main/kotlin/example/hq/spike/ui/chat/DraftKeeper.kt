package example.hq.spike.ui.chat

import android.content.SharedPreferences
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** Where saved drafts live, one text per chat. */
interface DraftStore {
    fun get(key: String): String
    fun put(key: String, text: String)
    fun remove(key: String)
}

class PrefsDraftStore(private val prefs: SharedPreferences) : DraftStore {
    override fun get(key: String): String = prefs.getString(key, "").orEmpty()
    override fun put(key: String, text: String) = prefs.edit().putString(key, text).apply()
    override fun remove(key: String) = prefs.edit().remove(key).apply()
}

/**
 * Keeps what is typed in the message box across a restart without rewriting the saved file on every key.
 *
 * SharedPreferences writes its whole file for each change, so a key per letter meant a disk write per letter on a
 * slow phone. A change now waits [waitMs] for the next one and only the last text is written. [read] answers from
 * what is waiting first, so a chat opened a moment after typing never sees an older draft. [flush] writes at once;
 * the screen calls it when the app leaves sight, so nothing typed is lost when the system ends the process after that.
 */
class DraftKeeper(private val store: DraftStore, private val scope: CoroutineScope, private val waitMs: Long = WAIT_MS) {
    private val lock = Any()
    private val waiting = LinkedHashMap<String, String>()
    private var timer: Job? = null

    fun read(key: String): String = synchronized(lock) { waiting[key] } ?: store.get(key)

    /** An empty draft is the same as none: nothing is kept for it. */
    fun save(key: String, text: String) {
        synchronized(lock) { waiting[key] = text }
        timer?.cancel()
        timer = scope.launch {
            delay(waitMs)
            flush()
        }
    }

    /** The draft is gone (sent): drop it now, and anything still waiting for it. */
    fun clear(key: String) {
        synchronized(lock) { waiting.remove(key) }
        store.remove(key)
    }

    fun flush() {
        val now = synchronized(lock) { waiting.toMap().also { waiting.clear() } }
        for ((key, text) in now) if (text.isEmpty()) store.remove(key) else store.put(key, text)
    }

    companion object {
        const val WAIT_MS = 400L
    }
}

/** The box after an edit is left: [kept] is the draft that was there before the edit began; files the old message carried (no phone uri) go, new ones stay. */
internal fun ChatUiState.afterEdit(kept: String): ChatUiState = copy(editing = null, draft = kept, files = files.filter { it.uri.isNotEmpty() })
