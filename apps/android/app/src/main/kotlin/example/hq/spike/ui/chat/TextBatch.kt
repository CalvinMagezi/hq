package example.hq.spike.ui.chat

import example.hq.spike.data.ChatEvent

/**
 * The words of a reply that is being written, held for a moment so the screen is redrawn about ten times a second instead of once per
 * chunk HQ sends. A fast model sends dozens of chunks a second, and every one made the phone parse the whole reply and lay it out again.
 * Chunks of one chat join into one; anything else that arrives first takes what is held, so the order of events never changes.
 */
class TextBatch {
    private val held = StringBuilder()
    private var thread: String? = null

    val isEmpty: Boolean get() = held.isEmpty()

    /** True when [event] can join what is held: the same chat, or nothing held yet. */
    fun accepts(event: ChatEvent.Text): Boolean = held.isEmpty() || thread == event.threadId

    fun add(event: ChatEvent.Text) {
        if (held.isEmpty()) thread = event.threadId
        held.append(event.text)
    }

    /** Everything held as one chunk, or null when nothing is. */
    fun take(): ChatEvent.Text? {
        if (held.isEmpty()) return null
        val out = ChatEvent.Text(thread, held.toString())
        held.setLength(0)
        thread = null
        return out
    }

    companion object {
        /** How long chunks are held. Short enough that words look like they arrive as written. */
        const val HOLD_MS = 100L
    }
}
