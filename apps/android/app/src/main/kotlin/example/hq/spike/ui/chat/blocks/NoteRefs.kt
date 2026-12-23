package example.hq.spike.ui.chat.blocks

import java.net.URLDecoder

/**
 * How a chat message points at a vault note, read exactly as apps/hq-web/src/lib/noteRefs.ts and the
 * path cleaning in vaultNoteStore.ts read it, so a reference opens the same note on the phone and in the browser.
 */
object NoteRefs {
    private const val MAX_REF = 300
    private val NOT_A_PATH = Regex("[\\r\\n\\t`<>*?\"|]")
    private val FORBIDDEN_START = listOf("http://", "https://", "//", "mailto:", "javascript:", "data:")

    /** The vault path for a backticked reference like `Notebooks/Projects/Plan.md`, or null when it is just code. */
    fun fromCode(text: String): String? {
        if (text != text.trim() || text.length > MAX_REF) return null
        if (NOT_A_PATH.containsMatchIn(text) || !text.contains('/') || !text.lowercase().endsWith(".md")) return null
        return sanitize(text)
    }

    /** The vault path a markdown link points at, or null for an ordinary link. */
    fun fromLink(href: String): String? {
        val h = href.trim()
        if (h.equals(example.hq.spike.finance.FinanceLimits.LEDGER_LINK, ignoreCase = true)) return example.hq.spike.finance.FinanceLimits.LEDGER_PATH
        if (h.startsWith("/api/note")) return sanitize(h)
        val noFragment = h.substringBefore('#')
        val isScheme = Regex("^(vault|note):", RegexOption.IGNORE_CASE).containsMatchIn(noFragment)
        val isMarkdownFile = !h.contains("://") && noFragment.lowercase().endsWith(".md")
        if (!isScheme && !isMarkdownFile) return null
        return sanitize(safeDecode(noFragment))
    }

    /**
     * `[[Note]]`, `[[folder/Note|Label]]` or `[[Note#Heading]]` as (target, label). The target is the note to open, so a
     * heading or block id after `#` is not part of it; the label keeps what was written when no label is given.
     * Read the same way as `parseWikilink` in apps/hq-web/src/lib/wikilinks.ts and the server's link reader.
     */
    fun wikilink(inner: String): Pair<String, String> {
        val parts = inner.split('|')
        val written = parts[0].trimEnd('\\').trim()
        val target = written.substringBefore('#').trim()
        return target to (parts.getOrNull(1)?.trim()?.ifEmpty { null } ?: written)
    }

    fun sanitize(raw: String?): String? {
        var p = raw?.trim().orEmpty()
        if (p.isEmpty()) return null
        if (p.startsWith("[[") && p.endsWith("]]")) p = p.substring(2, p.length - 2).trim()
        if (p.contains('|')) p = p.substringBefore('|').trim()
        val lower = p.lowercase()
        if (lower.startsWith("vault:")) p = p.substring(6).trim() else if (lower.startsWith("note:")) p = p.substring(5).trim()
        if (p.startsWith("/api/note")) {
            p = p.substringAfter("?path=", "").substringBefore('&').let { safeDecode(it) }
        }
        p = p.trim()
        if (p.isEmpty()) return null
        val l = p.lowercase()
        if (FORBIDDEN_START.any { l.startsWith(it) }) return null
        if (p.startsWith("/") || p.startsWith("\\") || p.contains("..")) return null
        return p
    }

    /** The name shown for a note path: the file name without `.md`. */
    fun title(path: String): String = path.substringAfterLast('/').removeSuffix(".md")

    /** "Projects › Agent-HQ" for `Notebooks/Projects/Agent-HQ/Plan.md`: the folders under the top one. */
    fun folderTrail(path: String): String {
        val folders = path.substringBeforeLast('/', "").split('/').filter { it.isNotEmpty() }
        return folders.drop(1).joinToString(" › ").ifEmpty { folders.joinToString(" › ") }
    }

    private fun safeDecode(s: String) = try { URLDecoder.decode(s, "UTF-8") } catch (e: IllegalArgumentException) { s }
}

/** Notes start with a YAML block between two `---` lines; the reader shows only what follows it. */
object NoteText {
    private val FENCE = Regex("^---\\s*$")

    private val YAML_LINE = Regex("^(\\s+\\S.*|-\\s.*|[A-Za-z_][\\w-]*\\s*:(?!//).*)$")
    private const val MAX_EXTRA_BLOCKS = 3
    private const val MAX_BLOCK_LINES = 30

    /**
     * What the reader shows. Some notes carry a second block (a tool added an empty one above the real one), so blocks that
     * follow the first are also hidden when every line in them reads like YAML. Display only: editing uses [withoutFirstBlock].
     */
    fun withoutFrontmatter(text: String): String {
        var rest = dropBlock(text, strict = false) ?: return text
        repeat(MAX_EXTRA_BLOCKS) { rest = dropBlock(rest.trimStart('\n'), strict = true) ?: return rest }
        return rest
    }

    /** What the editor holds: the server keeps only the first block when a note is saved, so a second one must stay in the text. */
    fun withoutFirstBlock(text: String): String = dropBlock(text, strict = false) ?: text

    /** Where the cursor goes to type under [heading]: the empty line below it, or the end of the text when it is not there. */
    fun caretUnder(text: String, heading: String): Int {
        val at = "\n$text\n".indexOf("\n$heading\n")
        if (at < 0) return text.length
        val after = minOf(at + heading.length + 1, text.length)
        return if (text.getOrNull(after) == '\n') after + 1 else after
    }

    private fun dropBlock(text: String, strict: Boolean): String? {
        val lines = text.lines()
        if (lines.isEmpty() || !FENCE.matches(lines[0])) return null
        val end = (1 until lines.size).firstOrNull { FENCE.matches(lines[it]) } ?: return null
        if (strict && (end - 1 > MAX_BLOCK_LINES || !lines.subList(1, end).all { it.isBlank() || YAML_LINE.matches(it) })) return null
        return lines.drop(end + 1).joinToString("\n").trimStart('\n')
    }
}
