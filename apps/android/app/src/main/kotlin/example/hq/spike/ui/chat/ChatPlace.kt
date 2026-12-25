package example.hq.spike.ui.chat

import example.hq.spike.data.StreamMark
import example.hq.spike.data.TopicRef

/**
 * What the screen keeps when it moves to another chat, or to another place in the same one. Pure, so each move can be tested without a phone.
 *
 * What the owner has in the box (words, files, notes, an open edit, the off-the-record switch) belongs to the chat it was put in: it stays when
 * the move ends in that same chat, and is left behind when it does not.
 */
object ChatPlace {
    /** Another chat is shown: nothing of the last one stays but what belongs to the whole app. [draft] is what was typed there before. */
    fun opened(s: ChatUiState, id: String, chat: TopicRef?, mainThreadId: String?, draft: String, job: StreamMark? = null): ChatUiState = s.copy(
        threadId = id, savedAtMs = null, earlier = chat == null && mainThreadId != null && id != mainThreadId, title = titleOf(s, id),
        messages = emptyList(), live = null, failed = false, hasOlder = false, hasNewer = false, focus = null, pressed = null, offerResult = null,
        replyCompletedInSession = false, sessions = SessionsUi(), job = job, besideChosen = null,
        topics = TopicsUi(config = s.topics.config, offerGone = s.topics.offerGone, chat = chat, chats = s.topics.chats, list = s.topics.list, said = s.topics.said),
    ).box(draft)

    /** The chat [id] at one message, for a search result. In the chat that is already open the box is left as it is. A topic's own chat says so in [topics]. */
    fun landed(s: ChatUiState, id: String, mainThreadId: String?, draft: String, messages: List<UiMessage>, hasOlder: Boolean, hasNewer: Boolean, focus: Focus, topics: TopicsUi): ChatUiState {
        val same = s.threadId == id
        val moved = s.copy(
            threadId = id, earlier = topics.chat == null && mainThreadId != null && id != mainThreadId, title = titleOf(s, id), messages = messages, hasOlder = hasOlder, hasNewer = hasNewer,
            // Live words would land in the middle of old messages. A place that reaches the newest message keeps the reply being written there.
            focus = focus, topics = topics, job = s.job.takeIf { same }, live = s.live.takeIf { same && !hasNewer }, failed = s.failed && same && !hasNewer, pressed = null, offerResult = null,
        )
        return if (same) moved else moved.copy(replyCompletedInSession = false, sessions = SessionsUi()).box(draft)
    }

    private fun titleOf(s: ChatUiState, id: String): String = s.chats.firstOrNull { it.id == id }?.title ?: s.title

    private fun ChatUiState.box(draft: String): ChatUiState =
        copy(draft = draft, contexts = emptyList(), files = emptyList(), editing = null, replyingTo = null, offRecord = false, wordFixes = emptyList())
}
