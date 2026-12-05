package example.hq.spike.ui.chat.blocks

/**
 * Long session and task ids make prose hard to read, so they are drawn short and the whole id waits behind a tap.
 * The same rules as the web app's `idChips.ts`: a helper's id (`hs-<tool>-<hex>`), a uuid, or `ses_`, `tsk_`, `ini_` followed by letters and digits.
 */
object IdChips {
    private const val SESSION = "\\bhs-([a-z0-9-]*?)-?([0-9a-f]{6,12})\\b"
    private const val UUID = "\\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\\b"
    private const val PREFIXED = "\\b(?:ses|tsk|ini)_[a-z0-9]{4,}\\b"
    private val SESSION_RE = Regex(SESSION)
    val ANY = Regex("$SESSION|$UUID|$PREFIXED")

    /** What a chip says: the helper's tool and the last four characters, or just the tail. */
    fun short(id: String): String {
        val tail = id.filter { it.isLetterOrDigit() }.takeLast(4)
        val name = SESSION_RE.find(id)?.groupValues?.get(1)?.trimEnd('-')?.takeIf { it.isNotEmpty() } ?: if (id.startsWith("hs-")) "helper" else ""
        return if (name.isNotEmpty()) "$name …$tail" else "…$tail"
    }

    /** One piece of a text: words, or an id to draw as a chip. */
    sealed interface Part {
        data class Words(val text: String) : Part
        data class Id(val full: String) : Part
    }

    /** Plain text cut into words and ids. */
    fun split(text: String): List<Part> {
        val out = mutableListOf<Part>()
        var at = 0
        for (m in ANY.findAll(text)) {
            if (m.range.first > at) out += Part.Words(text.substring(at, m.range.first))
            out += Part.Id(m.value)
            at = m.range.last + 1
        }
        if (at < text.length) out += Part.Words(text.substring(at))
        return out
    }
}
