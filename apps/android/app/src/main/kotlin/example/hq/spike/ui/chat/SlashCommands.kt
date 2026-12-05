package example.hq.spike.ui.chat

/** The server strips a leading `<hq-context>` block from the saved copy; the model still reads it. */
internal fun withContext(text: String, items: List<ContextRef>): String {
    if (items.isEmpty()) return text
    val list = items.joinToString("; ") { if (it.kind == ContextRef.Kind.Note) "note ${it.ref}" else "task ${it.ref} (${it.label})" }
    return "<hq-context>The user attached these. Read each one before you answer: $list</hq-context>\n\n$text"
}

/** There are no slash commands: `/clear` and `/topic` went with New chat, since HQ keeps one long chat. Typing either is told so. */
object SlashCommands {
    data class Command(val name: String, val args: String?)

    private val Retired = setOf("/clear", "/topic")

    fun parse(input: String): Command? {
        val t = input.trim()
        if (!t.startsWith("/")) return null
        val space = t.indexOf(' ')
        val name = (if (space < 0) t else t.substring(0, space)).lowercase()
        val args = if (space < 0) null else t.substring(space + 1).trim().ifEmpty { null }
        return if (name in Retired) Command(name, args) else null
    }
}
