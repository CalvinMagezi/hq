package example.hq.spike.ui.chat

import example.hq.spike.data.EditImpact
import example.hq.spike.data.MessageHit
import example.hq.spike.data.Topic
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
    /** Messages being picked to fold into a topic, or to move out of one. While it is set the box below is the fold bar. */
    val pick: TopicPick? = null,
    /** "Fix this topic" is open. */
    val fix: TopicFix? = null,
    /** The list of topics a fold, a move or a merge picks from. */
    val choice: TopicChoice? = null,
    /** Subjects HQ offered to fold that were folded or refused (by [FoldDeclines.key]); the offer is not drawn again. */
    val offerGone: Set<String> = emptySet(),
    /** An edit or a regenerate that would also remove messages kept in topics, waiting for the owner to say go ahead. */
    val drop: EditDrop? = null,
    /** The open thread is this topic's own chat; null in the main chat and in any other. */
    val chat: TopicRef? = null,
    /** The topics that have a chat of their own, as the server lists them: what runs there and what waits. */
    val chats: List<Topic> = emptyList(),
    /** What HQ knows of the open topic chat ([chat]): where it stands and how much was said. Null until it has answered. */
    val chatDetail: TopicDetail? = null,
    /** The topic tapped whose chat HQ is still making: the screen says so at once instead of sitting on the list. */
    val opening: TopicRef? = null,
    /** What was said about the open topic chat's topic, so the chat shows the whole conversation. Null until HQ has answered. */
    val chatPast: TopicPast? = null,
    /** Every topic, for the Topics screen. */
    val list: TopicList = TopicList(),
    /** What was said inside topics that holds the words typed on the Topics screen. */
    val said: TopicSaid = TopicSaid(),
) {
    val on: Boolean get() = config?.enabled == true
    /** This HQ gives each topic a chat of its own (contract 2). */
    val hasChats: Boolean get() = on && (config?.contract ?: 0) >= 2
}

/** Every topic, as the Topics screen draws them. [topics] is null until HQ has answered once; [failed] when it was asked and did not. */
data class TopicList(val topics: List<Topic>? = null, val failed: Boolean = false)

/**
 * The messages found for [query], each with the topic it belongs to. [working] while HQ is asked again: the last [hits] stay until the new
 * ones come, so the list does not blank at every pause in typing. [partial]: no message holds every word.
 */
data class TopicSaid(val query: String = "", val hits: List<MessageHit> = emptyList(), val working: Boolean = false, val failed: Boolean = false, val partial: Boolean = false)

enum class PickMode { Fold, Move }

/** Picking messages (board T-Phone-Fold). [from] is the topic they leave when moving; [into] and [name] say where a fold goes. */
data class TopicPick(
    val mode: PickMode,
    val ids: Set<String> = emptySet(),
    val from: TopicRef? = null,
    val into: TopicRef? = null,
    val name: String = "",
    val busy: Boolean = false,
)

enum class FixStep { List, Rename, Remove }

/** "Fix this topic" (board T-Phone-Fix) for [ref]; [keptOpen] is read from the topic when it opens. */
data class TopicFix(val ref: TopicRef, val keptOpen: Boolean = false, val step: FixStep = FixStep.List, val name: String = ref.name, val busy: Boolean = false)

enum class ChoosePurpose { FoldInto, MoveTo, MergeInto }

/** The topics to choose from, most recent first. [topics] is null while they are being read. */
data class TopicChoice(
    val purpose: ChoosePurpose,
    /** A topic the list leaves out: the one being merged or moved from. */
    val exclude: String? = null,
    val query: String = "",
    val topics: List<Topic>? = null,
    val failed: Boolean = false,
)

/** An edit held back until the owner has seen what it removes (board T-Gaps): what to send again if they say go ahead. */
data class EditDrop(
    val impact: EditImpact,
    val replaceFrom: String,
    val text: String,
    val files: List<example.hq.spike.ui.chat.blocks.Attachment>,
    val contexts: List<ContextRef>,
    /** It was typed in the box: sending it clears the box, as a plain send does. */
    val fromComposer: Boolean,
)
