package example.hq.spike.voice

import example.hq.spike.data.HqClient
import kotlin.coroutines.cancellation.CancellationException

/** Where a spoken question goes: the one main chat, the same place the chat screen sends to. */
object MainChat {
    /** The main chat's id from the thread list's header (one thread asked for, so it is cheap), or null when HQ is older than that or does not answer. */
    suspend fun lookup(client: HqClient): String? = try {
        client.threads(limit = 1).mainThreadId
    } catch (e: CancellationException) {
        throw e
    } catch (e: Exception) {
        null
    }
}
