package example.hq.spike.ui.chat

/** Where the answer to a question about a note stands. */
sealed interface AskReply {
    /** The question is on its way, waiting its turn, or HQ is still writing. */
    data object Waiting : AskReply

    /** The question never reached HQ; the chat has it with Try again. */
    data object NotSent : AskReply

    /** HQ answered: the reply's own words. */
    data class Answered(val text: String) : AskReply
}

/** What a note page shows under the note for the question asked there: the question, and the answer so far. */
data class NoteAskCard(val path: String, val question: String, val reply: AskReply)

/**
 * A question asked from a note is an ordinary chat message whose first line is the note's path in backticks, then a blank line, then
 * the words, the same message the web sends. So the note's card is read from the thread's messages and needs no memory of its own:
 * it is still there after the notes close and after the app restarts.
 */
object NoteAsks {
    /** How much of the answer the card quotes before "Open in chat" takes over. */
    const val QUOTE_CHARS = 280

    private val ASKED = Regex("^`([^`\\n]+\\.md)`\\r?\\n\\r?\\n(.+)$", setOf(RegexOption.DOT_MATCHES_ALL, RegexOption.IGNORE_CASE))

    /** The message a question about the note at [path] is sent as. */
    fun askText(path: String, words: String): String = "`$path`\n\n${words.trim()}"

    /** The note's path and the words, from a message written by [askText]; null for any other message. */
    fun parse(text: String): Pair<String, String>? {
        if (!text.startsWith('`')) return null
        val m = ASKED.matchEntire(text.trim()) ?: return null
        val words = m.groupValues[2].trim()
        return if (words.isEmpty()) null else m.groupValues[1] to words
    }

    /**
     * The latest question asked from each note, with its answer: the first reply after that question. A question that did not
     * leave the phone says so; one still waiting its turn or being answered is Waiting.
     */
    fun cards(messages: List<UiMessage>): List<NoteAskCard> {
        val latest = LinkedHashMap<String, Int>()
        messages.forEachIndexed { i, m -> if (m.speaker == Speaker.User) parse(m.text)?.let { (path, _) -> latest[path] = i } }
        return latest.map { (path, at) ->
            val asked = messages[at]
            val answer = messages.drop(at + 1).firstOrNull { it.speaker == Speaker.Reply && it.text.isNotBlank() }
            val reply = when {
                asked.notSent || asked.refused != null -> AskReply.NotSent
                answer != null -> AskReply.Answered(answer.text)
                else -> AskReply.Waiting
            }
            NoteAskCard(path, parse(asked.text)!!.second, reply)
        }
    }

    /** The card for the note at [path], if a question was asked from it. */
    fun cardFor(cards: List<NoteAskCard>, path: String): NoteAskCard? = cards.firstOrNull { it.path == path }

    /** The first lines of an answer, plain, cut on a word. */
    fun quote(text: String): String = ReplyText.cut(example.hq.spike.ui.chat.blocks.Plain.oneLine(text), QUOTE_CHARS)
}
