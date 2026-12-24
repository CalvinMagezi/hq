package example.hq.spike.ui.chat

/**
 * Where the owner was reading in each chat, kept while the app lives. Going to the Vault and back, or into a topic's chat and back, takes
 * the message list off the screen; without this it came back at the latest message. The place is the message, not its number in
 * the list, so messages that arrived meanwhile do not move it. Touched on the main thread only.
 */
internal object ReadingPlace {
    /** The row at the bottom edge ([key]) and how far it was scrolled; [newest] is the newest row at the time, [near] that the reader was at or by the latest. */
    data class At(val key: String, val offset: Int, val near: Boolean, val newest: String?)

    private const val CHATS = 20
    private val kept = object : LinkedHashMap<String, At>() {
        override fun removeEldestEntry(eldest: Map.Entry<String, At>?): Boolean = size > CHATS
    }
    private var openedFocus: Focus? = null

    fun leave(chat: String, at: At?) {
        kept.remove(chat)
        if (at != null) kept[chat] = at
    }

    /**
     * The row of [newestFirst] to open at and its offset, or null for the latest: nothing was kept, the row is gone, or the
     * reader was by the latest and something new has come since, which is what they come back for.
     */
    fun of(chat: String, newestFirst: List<ChatItem>): Pair<Int, Int>? {
        val at = kept[chat] ?: return null
        if (at.near && newestFirst.firstOrNull()?.key != at.newest) return null
        return newestFirst.indexOfFirst { it.key == at.key }.takeIf { it >= 0 }?.let { it to at.offset }
    }

    /** True once for each search result opened: a list that comes back on screen must not run to an old result again. */
    fun takeFocus(focus: Focus): Boolean {
        if (focus === openedFocus) return false
        openedFocus = focus
        return true
    }

    fun forget() {
        kept.clear()
        openedFocus = null
    }
}
