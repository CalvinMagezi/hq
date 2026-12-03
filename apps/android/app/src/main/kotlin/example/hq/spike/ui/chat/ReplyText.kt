package example.hq.spike.ui.chat

import example.hq.spike.ui.chat.blocks.Plain

/** Words taken out of a reply's markdown for a name: the title of a note saved from it, and the task it starts. */
object ReplyText {
    /** Where a note saved from a chat goes: the folder new notes go to, the same one the web uses. */
    const val SAVE_FOLDER = "Notebooks/Inbox"

    private val HEADING = Regex("^\\s{0,3}#{1,6}\\s+(.+)$", RegexOption.MULTILINE)
    private val PARAGRAPH_BREAK = Regex("\\n\\s*\\n")
    private val FIRST_SENTENCE = Regex("^.*?[.!?](?=\\s|$)")

    /** The reply's first heading, else its first sentence, cut at [max]; empty when there is nothing to name it by. */
    fun title(markdown: String?, max: Int = 60): String {
        if (markdown.isNullOrBlank()) return ""
        val heading = HEADING.find(markdown)?.groupValues?.get(1)
        val source = Plain.oneLine(heading ?: markdown.split(PARAGRAPH_BREAK).first())
        val sentence = FIRST_SENTENCE.find(source)?.value ?: source
        return cut(sentence.trimEnd('.', '!', '?'), max)
    }

    /** A line cut at [max] on a word, with an ellipsis. */
    fun cut(text: String, max: Int): String {
        if (text.length <= max) return text
        val head = text.take(max)
        val space = head.lastIndexOf(' ')
        return (if (space > max / 2) head.take(space) else head).trimEnd() + "…"
    }
}
