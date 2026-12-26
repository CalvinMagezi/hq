package example.hq.spike.ui.chat

import example.hq.spike.data.TopicDetail
import example.hq.spike.data.TopicItem

/**
 * The chats just left, held in memory, so going back to one draws it at once and HQ's newest page then lands on top of it. Without this every
 * move between the main chat and a topic emptied the screen until HQ answered. Nothing is written to disk, and a Private chat is not held.
 */
class ChatKept(private val room: Int = ROOM) {
    private class Kept(
        val messages: List<UiMessage>, val hasOlder: Boolean, val items: List<TopicItem>, val rev: Long, val older: String?,
        val detail: TopicDetail?, val past: TopicPast?,
    )

    private val held = object : LinkedHashMap<String, Kept>(16, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Kept>): Boolean = size > room
    }

    /** Holds what is on screen as [s] is about to be left. An old place opened from a search result is not held: its way back is the latest. */
    fun leaving(s: ChatUiState) {
        val id = s.threadId ?: return
        if (s.hasNewer || s.chats.any { it.id == id && it.isPrivate }) {
            held.remove(id)
            return
        }
        // What is still on its way belongs to the outbox and the socket, which draw it again themselves.
        val saved = s.messages.filterNot { it.queued || it.sending || it.id.startsWith("local-") || it.id.startsWith("streamed-") }
        if (saved.isEmpty() && s.topics.chatPast == null) return
        held[id] = Kept(saved, s.hasOlder, s.topics.items, s.topics.rev, s.topics.older, s.topics.chatDetail, s.topics.chatPast)
    }

    /** [s], just opened on another chat and still empty, with what was held for it; [s] itself when nothing was. */
    fun back(s: ChatUiState): ChatUiState {
        val kept = s.threadId?.let { held[it] } ?: return s
        val on = s.topics.on
        return s.copy(
            messages = kept.messages, hasOlder = kept.hasOlder,
            topics = s.topics.copy(
                items = if (on) kept.items else emptyList(), rev = if (on) kept.rev else 0, older = if (on) kept.older else null,
                chatDetail = kept.detail.takeIf { s.topics.chat != null }, chatPast = kept.past.takeIf { p -> p != null && p.topicId == s.topics.chat?.id },
            ),
        )
    }

    private companion object {
        const val ROOM = 8
    }
}
