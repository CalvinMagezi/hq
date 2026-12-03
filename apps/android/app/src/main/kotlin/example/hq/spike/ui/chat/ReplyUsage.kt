package example.hq.spike.ui.chat

import example.hq.spike.data.ToolStep
import java.net.URI
import java.net.URISyntaxException
import org.json.JSONObject

/** A note HQ read for a reply: where it lives and the name to show. */
data class UsedNote(val path: String, val title: String)

/** A web page HQ read for a reply: the address, and the short form shown ("supplier.example.com/prices"). */
data class UsedPage(val url: String, val label: String)

/** What a finished reply drew on: the notes it read, the pages it opened, how many steps it took, and how long they ran. */
data class ReplyUsage(val notes: List<UsedNote>, val pages: List<UsedPage>, val steps: Int, val seconds: Int?) {
    val isEmpty: Boolean get() = notes.isEmpty() && pages.isEmpty() && steps == 0
}

/** Builds [ReplyUsage] from the tool steps a saved reply carries. Pure: nothing here asks HQ for more than the reply already holds. */
object ReplyUsages {
    private val NOTE_READS = setOf("vault_read", "vault_read_section", "vault_outline")
    private const val WEB_FETCH = "web_fetch"
    private const val MAX_LABEL = 60

    fun of(tools: List<ToolStep>): ReplyUsage {
        val notes = LinkedHashMap<String, UsedNote>()
        val pages = LinkedHashMap<String, UsedPage>()
        for (step in tools) {
            val (name, args) = ToolWords.call(step)
            when {
                name in NOTE_READS -> path(args)?.let { p -> notes.getOrPut(p) { UsedNote(p, titleOf(p)) } }
                name == WEB_FETCH -> url(args)?.let { u -> pages.getOrPut(u) { UsedPage(u, labelOf(u)) } }
            }
        }
        val ms = tools.mapNotNull { it.durationMs }.sum()
        // Whole seconds, never "0 s" for a step that did run.
        val seconds = if (ms > 0) ((ms + 500) / 1000).toInt().coerceAtLeast(1) else null
        return ReplyUsage(notes.values.toList(), pages.values.toList(), ToolWords.lines(tools).size, seconds)
    }

    private fun path(args: JSONObject?): String? = (args?.opt("path") as? String)?.trim()?.takeIf { it.isNotEmpty() }

    private fun url(args: JSONObject?): String? = (args?.opt("url") as? String)?.trim()?.takeIf { it.startsWith("http://") || it.startsWith("https://") }

    /** "Projects/Supplier quotes/Supplier quote comparison.md" reads as "Supplier quote comparison". */
    fun titleOf(path: String): String = path.split('/').lastOrNull { it.isNotBlank() }?.removeSuffix(".md")?.ifBlank { path } ?: path

    /** "https://www.supplier.example.com/prices?x=1" reads as "supplier.example.com/prices". */
    fun labelOf(url: String): String {
        val uri = try { URI(url) } catch (e: URISyntaxException) { return url.take(MAX_LABEL) }
        val host = uri.host?.removePrefix("www.") ?: return url.take(MAX_LABEL)
        val path = uri.path.orEmpty().trimEnd('/')
        val label = host + path
        return if (label.length > MAX_LABEL) label.take(MAX_LABEL - 1).trimEnd() + "…" else label
    }
}
