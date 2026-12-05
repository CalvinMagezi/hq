package example.hq.spike.ui.chat

import android.content.SharedPreferences

/** Which messages can be picked and in what order they go to the server. Pure. */
object TopicPicks {
    /** Unsaved messages carry a local id until the server has them. */
    fun isSaved(id: String): Boolean = !id.startsWith("local-") && !id.startsWith("streamed-")

    /** The server's own rule: a message saved in the chat, and never one off the record (those are never grouped). */
    fun pickable(m: UiMessage): Boolean = isSaved(m.id) && !m.offRecord && !m.queued && !m.sending

    fun toggled(ids: Set<String>, id: String): Set<String> = if (id in ids) ids - id else ids + id

    /** The picked ids in the order the messages are shown, which is the order the server files them. */
    fun inOrder(messages: List<UiMessage>, ids: Set<String>): List<String> = messages.filter { it.id in ids }.map { it.id }
}

/** HQ's fold offer, when one is to be drawn: topics on, the newest message carries one, nothing is being written, and it was not folded or refused. */
object TopicsSuggestion {
    fun offer(state: ChatUiState): example.hq.spike.data.FoldOffer? {
        if (!state.topics.on || state.live != null || state.topics.page != null) return null
        val offer = state.messages.lastOrNull()?.work?.foldOffer ?: return null
        return offer.takeIf { FoldDeclines.key(it.name) !in state.topics.offerGone }
    }
}

/** "Not now" on a fold suggestion is remembered per subject on this phone, so HQ does not ask about the same subject twice. Port of `topicSuggest.ts`. */
object FoldDeclines {
    /** Enough to remember a long while, small enough to stay a few kilobytes. */
    const val KEEP = 200

    /** The same name in a different case or with stray spaces is the same subject. */
    fun key(name: String): String = name.trim().lowercase().replace(Regex("\\s+"), " ")

    /** [list] with [name] last (once), and no more than [KEEP] kept, oldest dropped. Blank names are not remembered. */
    fun with(list: List<String>, name: String): List<String> {
        val k = key(name)
        if (k.isEmpty()) return list
        return (list.filter { it != k } + k).takeLast(KEEP)
    }
}

/** The declined subjects, on this phone only. */
class FoldDeclineStore(private val prefs: SharedPreferences) {
    fun all(): Set<String> = prefs.getString(KEY, "").orEmpty().split('\n').filter { it.isNotEmpty() }.toSet()

    fun decline(name: String) {
        val next = FoldDeclines.with(prefs.getString(KEY, "").orEmpty().split('\n').filter { it.isNotEmpty() }, name)
        prefs.edit().putString(KEY, next.joinToString("\n")).apply()
    }

    companion object {
        const val PREFS = "topic_suggest"
        private const val KEY = "declined"
    }
}
