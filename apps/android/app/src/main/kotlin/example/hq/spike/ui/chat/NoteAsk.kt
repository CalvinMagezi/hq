package example.hq.spike.ui.chat

/** A question asked about a note from the note's own page: which note, and the words, so its answer can be found in the thread. */
data class NoteAsk(val path: String, val question: String)

/** Where the answer to a question about a note stands. */
sealed interface AskReply {
    /** The question is on its way, waiting its turn, or HQ is still writing. */
    data object Waiting : AskReply

    /** HQ answered: the reply's own words. */
    data class Answered(val text: String) : AskReply
}

/** What a note page shows under the note for the question asked there: the question, and the answer so far. */
data class NoteAskCard(val path: String, val question: String, val reply: AskReply)

object NoteAsks {
    /** How much of the answer the card quotes before "Open in chat" takes over. */
    const val QUOTE_CHARS = 280

    /**
     * The card for [ask], read from the thread: the answer is the first reply after the last message that holds the question.
     * Null when nothing was asked from a note page.
     */
    fun card(messages: List<UiMessage>, ask: NoteAsk?): NoteAskCard? {
        ask ?: return null
        val asked = messages.indexOfLast { it.speaker == Speaker.User && it.text.contains(ask.question) }
        val answer = if (asked < 0) null else messages.drop(asked + 1).firstOrNull { it.speaker == Speaker.Reply && it.text.isNotBlank() }
        return NoteAskCard(ask.path, ask.question, if (answer == null) AskReply.Waiting else AskReply.Answered(answer.text))
    }

    /** The first lines of an answer, plain, cut on a word. */
    fun quote(text: String): String = ReplyText.cut(example.hq.spike.ui.chat.blocks.Plain.oneLine(text), QUOTE_CHARS)
}
