package example.hq.spike.ui.chat

import example.hq.spike.data.TopicDetail
import example.hq.spike.data.TopicItem
import example.hq.spike.data.TopicRef
import example.hq.spike.data.TopicsConfig

/** Where a topic opened as a page stands (board T-Phone-Thread). */
enum class TopicPhase { Loading, Ready, Failed, Gone }

/**
 * A topic open as a page over the chat: its own messages across every stretch, the links of its page, and the cursors of its list.
 * The chat under it stays where it was, so Back returns to the same place. The composer below is the chat's own, and what it sends is filed here.
 */
data class TopicPage(
    val topic: TopicRef,
    val phase: TopicPhase = TopicPhase.Loading,
    val detail: TopicDetail? = null,
    /** Oldest first, as the server sent them. */
    val messages: List<UiMessage> = emptyList(),
    val older: String? = null,
    val newer: String? = null,
    /** The message the page opens at (a card's first message, a search hit), until the list has scrolled to it. */
    val focus: Focus? = null,
    /** An older page is being read, so a second request does not start. */
    val paging: Boolean = false,
    /** The last chat message that existed when the page was read: what the chat appends after it (a question just sent, a reply that just ended) is drawn at the page's foot. */
    val afterId: String? = null,
)

/** Everything the chat knows about topics. With no [config], or a config that is off, the chat is today's flat chat and nothing here is drawn. */
data class TopicsUi(
    /** `GET /api/topics/config`; null while it has not answered and on an HQ that has no topics. */
    val config: TopicsConfig? = null,
    /** The main chat's mixed list, oldest first. Empty means the flat list. */
    val items: List<TopicItem> = emptyList(),
    /** The newest change this phone has seen; a `topics:sync` carrying a smaller one needs no refetch. */
    val rev: Long = 0,
    val older: String? = null,
    val newer: String? = null,
    val page: TopicPage? = null,
    /** The group row whose topics are listed in a sheet (its `item_id`). */
    val groupOpen: String? = null,
    /** The owner came back after a while: the fold line is drawn for the folds since they left. Null when they were not away long enough. */
    val away: AwayReturn? = null,
) {
    val on: Boolean get() = config?.enabled == true
}
