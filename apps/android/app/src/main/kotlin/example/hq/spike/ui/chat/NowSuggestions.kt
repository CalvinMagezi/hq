package example.hq.spike.ui.chat

import org.json.JSONObject

/**
 * One thing HQ says while the chat is idle (`GET /api/suggestions/now`): what is due, what waits on the person, what an older chat
 * left open. HQ picks and ranks them from the phone's own tasks and chats; this class only carries them.
 */
data class NowSuggestion(
    /** HQ's identity for it, which the answers are kept under. */
    val key: String,
    val kind: String,
    /** What the pill says. */
    val label: String,
    /** The request a tap sends. */
    val prompt: String,
)

object NowSuggestions {
    const val MAX = 2
    private const val MATTER_KIND = "now_matter"

    /** The answers `POST /api/suggestions/now/answer` takes besides a tap. */
    const val DISMISSED = "dismissed"
    const val DONE = "done"
    const val TAPPED = "tapped"

    /** Only an open matter can be finished from here; a due task is finished in Tasks. */
    fun canFinish(s: NowSuggestion): Boolean = s.kind == MATTER_KIND

    /** The well-formed suggestions of HQ's answer, at most [MAX]. A body that is not what HQ sends gives none. */
    fun parse(body: String): List<NowSuggestion> {
        val list = (try { JSONObject(body).optJSONArray("suggestions") } catch (e: org.json.JSONException) { null }) ?: return emptyList()
        return (0 until list.length()).mapNotNull { list.optJSONObject(it) }
            .mapNotNull { o ->
                val key = o.optString("key").trim()
                val kind = o.optString("kind").trim()
                val label = o.optString("label").trim()
                val prompt = o.optString("prompt").trim()
                if (key.isEmpty() || kind.isEmpty() || label.isEmpty() || prompt.isEmpty()) null else NowSuggestion(key, kind, label, prompt)
            }
            .take(MAX)
    }

    fun without(list: List<NowSuggestion>, key: String): List<NowSuggestion> = list.filter { it.key != key }

    /**
     * What the idle slot shows: only when the phone is connected, nothing else wants attention, no reply is being written or failed,
     * and nothing is typed. The person is looking at the chat, not in the middle of something.
     */
    fun forState(state: ChatUiState, hasApproval: Boolean, hasProblemBar: Boolean): List<NowSuggestion> {
        if (!state.connected || hasApproval || hasProblemBar) return emptyList()
        if (state.offered != null || state.offerResult != null || state.localOffer != null) return emptyList()
        if (state.live != null || state.failed || state.draft.isNotEmpty() || state.earlier) return emptyList()
        return state.now
    }
}
