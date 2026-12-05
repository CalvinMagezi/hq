package example.hq.spike.voice

import android.content.Context
import example.hq.spike.data.HqClient
import kotlin.coroutines.cancellation.CancellationException

/** Where a spoken question goes: the one main chat, the same place the chat screen sends to. */
object MainChat {
    private const val PREFS = "voice"
    private const val KEY = "main_chat"

    /**
     * The main chat's id from the thread list's header (one thread asked for, so it is cheap). An HQ that names none gives null.
     * When HQ does not answer, the id seen last time stands in, so a question can still wait in the right chat.
     */
    suspend fun lookup(c: Context, client: HqClient): String? = try {
        client.threads(limit = 1).mainThreadId.also { it?.let { id -> remember(c, id) } }
    } catch (e: CancellationException) {
        throw e
    } catch (e: Exception) {
        cached(c)
    }

    fun remember(c: Context, id: String) {
        val prefs = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        if (prefs.getString(KEY, null) != id) prefs.edit().putString(KEY, id).apply()
    }

    fun cached(c: Context): String? = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(KEY, null)
}
