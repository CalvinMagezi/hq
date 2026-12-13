package example.hq.spike.ui.chat

/**
 * What one row of the conversation reads of the chat besides its own message: the messages (for a quoted one, a send status and a
 * card's answer), whether an edit is open, and whether the phone is offline or a reply is running.
 *
 * It exists so that a row is not handed the whole chat state. That changes with every key typed and every streamed word, and a row
 * that takes it is drawn again each time; a row that takes this, built once per change of these four, is not.
 */
data class MessageContext(
    val messages: List<UiMessage>,
    val editing: String?,
    val offline: Boolean,
    val running: Boolean,
    val threadId: String? = null,
    val onMarkReviewed: (suspend (String, String) -> Unit)? = null,
    val onRefreshThread: () -> Unit = {},
)

object ChatItems {
    /**
     * The kind of row, for the list to reuse a row it has scrolled away for another of the same kind. A question and a reply are two kinds:
     * their rows share almost nothing.
     */
    fun contentType(item: ChatItem): Any = if (item is ChatItem.Bubble) item.message.speaker else item.javaClass
}
