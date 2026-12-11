package example.hq.spike.voice

import android.content.Context
import example.hq.spike.ui.chat.DraftKeeper
import example.hq.spike.ui.chat.DraftStore
import example.hq.spike.ui.chat.PrefsDraftStore
import kotlinx.coroutines.CoroutineScope

/**
 * The words on the voice sheet that were not sent, kept on the phone so a call, another app or a closed sheet does not lose
 * them. They come back the next time the sheet opens, within [KEEP_MS], and go when they are sent, started over, or too old. It
 * is the same private storage the chat box uses for its draft; nothing leaves the phone.
 */
class VoiceDraft(store: DraftStore, scope: CoroutineScope, private val now: () -> Long = System::currentTimeMillis) {
    private val keeper = DraftKeeper(store, scope)

    /** Saves [text] a moment after the last change; empty text is the same as none. */
    fun save(text: String) {
        if (text.isBlank()) keeper.clear(KEY) else keeper.save(KEY, now().toString() + SEP + text)
    }

    /** What was left, or null when there is nothing or it has gone stale (and then it is dropped). */
    fun load(): String? {
        val raw = keeper.read(KEY)
        val cut = raw.indexOf(SEP)
        val at = if (cut > 0) raw.substring(0, cut).toLongOrNull() else null
        val text = if (at != null) raw.substring(cut + 1) else ""
        if (at == null || text.isBlank() || now() - at > KEEP_MS || at > now() + KEEP_MS) {
            if (raw.isNotEmpty()) keeper.clear(KEY)
            return null
        }
        return text
    }

    fun clear() = keeper.clear(KEY)

    /** Writes what is waiting now: the sheet is leaving and its scope is about to end. */
    fun flush() = keeper.flush()

    companion object {
        const val KEY = "voice"
        const val SEP = '\n'
        /** Long enough for a call or a meeting, short enough that yesterday's half-sentence is not waiting. */
        const val KEEP_MS = 3 * 60 * 60 * 1000L
        private const val PREFS = "voice_draft"

        fun of(context: Context, scope: CoroutineScope) = VoiceDraft(PrefsDraftStore(context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)), scope)
    }
}
