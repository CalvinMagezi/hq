package example.hq.spike.ui.inbox

import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

/** The message an approval would send, as its card quotes it: who it goes to and its first two lines. */
data class MessageQuote(val to: String?, val lines: List<String>, val more: Boolean) {
    /** The lines as the card shows them, with an ellipsis when the message goes on. */
    val shown: String get() = lines.joinToString("\n") + if (more) "…" else ""
}

/**
 * What a request to send something quotes: the message itself, not the tool call that would send it. Read from the arguments
 * HQ sent with the request, for a tool whose name says it sends. Anything else (a tool with no message in it, arguments that are
 * not JSON, a message that is only blank lines) is null, and the card keeps its own words.
 */
object MessageQuotes {
    private const val LINES = 2
    private const val DEPTH = 2
    private val SEND_HINTS = listOf("send", "reply", "mail", "message", "notify", "sms", "post")
    private val TEXT_KEYS = listOf("body", "message", "text", "content")
    private val TO_KEYS = listOf("to", "recipient", "recipients", "email", "channel", "chat")
    private val NESTED = listOf("args", "arguments", "params", "input", "json", "message")

    fun of(tool: String?, args: String?): MessageQuote? {
        if (tool.isNullOrBlank() || args.isNullOrBlank()) return null
        val name = tool.lowercase()
        if (SEND_HINTS.none { it in name }) return null
        val root = try { JSONObject(args.trim()) } catch (e: JSONException) { return null }
        val text = find(root, TEXT_KEYS, DEPTH) ?: return null
        val lines = text.lines().map { it.trim() }.filter { it.isNotEmpty() }
        if (lines.isEmpty()) return null
        return MessageQuote(find(root, TO_KEYS, DEPTH), lines.take(LINES), lines.size > LINES)
    }

    /** The first of [keys] that holds words (a list of them reads as "a, b"), looking one level into the objects that usually wrap them. */
    private fun find(o: JSONObject, keys: List<String>, depth: Int): String? {
        for (key in keys) {
            when (val v = o.opt(key)) {
                is String -> if (v.isNotBlank()) return v
                is JSONArray -> words(v)?.let { return it }
            }
        }
        if (depth <= 1) return null
        for (key in NESTED) o.optJSONObject(key)?.let { inner -> find(inner, keys, depth - 1)?.let { return it } }
        return null
    }

    private fun words(a: JSONArray): String? = (0 until a.length()).mapNotNull { (a.opt(it) as? String)?.trim()?.takeIf(String::isNotEmpty) }.takeIf { it.isNotEmpty() }?.joinToString(", ")
}
