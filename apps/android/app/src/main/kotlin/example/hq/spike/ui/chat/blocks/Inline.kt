package example.hq.spike.ui.chat.blocks

/** One piece of a line of Markdown. Marks can sit inside each other, so the pieces that hold words hold pieces. */
sealed interface Inline {
    data class Words(val text: String) : Inline
    data class Bold(val inside: List<Inline>) : Inline
    data class Italic(val inside: List<Inline>) : Inline
    data class Struck(val inside: List<Inline>) : Inline
    data class Code(val text: String) : Inline
    /** `[[note]]`: what is between the brackets. */
    data class Wiki(val inner: String) : Inline
    data class Link(val label: List<Inline>, val href: String) : Inline
    /** A web address written out in the text. */
    data class Url(val url: String) : Inline

    companion object {
        /** A mark hugs its words, so "2 * 3 * 4", a file pattern before a space and a_name_like_this are left as written. */
        private val MARK = Regex(
            """\\([*_`~\[\]])""" +
                """|`{1,2}([^`]+)`{1,2}""" +
                """|\*{3}(?=[^\s*])([\s\S]+?)(?<=\S)\*{3}""" +
                """|\*\*(?=\S)([\s\S]+?)(?<=\S)\*\*""" +
                """|\[\[([^\]]+)]]""" +
                """|!?\[([^\]]+)]\(([^)]+)\)""" +
                """|<?(https?://[^\s<>"`]+)>?""" +
                """|~~(?=\S)([\s\S]+?)(?<=\S)~~""" +
                """|(?<![\w*])\*(?=[^\s*])([^*\n]+?)(?<=\S)\*(?![\w*])""" +
                """|(?<!\w)_(?=[^\s_])([^_\n]+?)(?<=\S)_(?!\w)""" +
                """|<br\s*/?>""",
        )
        private const val ENDS_A_SENTENCE = ".,;:!?'*_~"
        /** Marks inside marks past this depth stay as they were written: a reply never nests them, a hostile page might. */
        private const val MAX_DEPTH = 4

        fun parse(text: String): List<Inline> = parse(text, 0)

        private val ADDRESS = Regex("""https?://[^\s<>"`]+""")

        /** Where the web addresses in plain words are, each without the punctuation that only ends the sentence. */
        fun addresses(text: String): List<IntRange> = ADDRESS.findAll(text).map { m -> m.range.first until m.range.first + trimmed(m.value).length }
            .filter { text.substring(it).substringAfter("://").isNotEmpty() }.toList()

        private fun parse(text: String, depth: Int): List<Inline> {
            if (depth > MAX_DEPTH) return listOf(Words(text))
            val out = mutableListOf<Inline>()
            val words = StringBuilder()
            fun put(piece: Inline) {
                if (words.isNotEmpty()) { out += Words(words.toString()); words.clear() }
                out += piece
            }
            var at = 0
            while (true) {
                val m = MARK.find(text, at) ?: break
                words.append(text, at, m.range.first)
                at = m.range.last + 1
                fun part(i: Int) = m.groups[i]?.value
                val url = part(8)
                when {
                    part(1) != null -> words.append(part(1))
                    part(2) != null -> put(Code(part(2)!!))
                    part(3) != null -> put(Bold(listOf(Italic(parse(part(3)!!, depth + 1)))))
                    part(4) != null -> put(Bold(parse(part(4)!!, depth + 1)))
                    part(5) != null -> put(Wiki(part(5)!!))
                    part(6) != null -> put(Link(parse(part(6)!!, depth + 1), part(7)!!))
                    url != null -> {
                        val address = trimmed(url)
                        put(Url(address))
                        // What was only the end of the sentence is read again as text.
                        if (address.length < url.length) at = m.groups[8]!!.range.first + address.length
                    }
                    part(9) != null -> put(Struck(parse(part(9)!!, depth + 1)))
                    part(10) != null -> put(Italic(parse(part(10)!!, depth + 1)))
                    part(11) != null -> put(Italic(parse(part(11)!!, depth + 1)))
                    else -> words.append('\n')
                }
            }
            words.append(text, at, text.length)
            if (words.isNotEmpty()) out += Words(words.toString())
            return out
        }

        /** An address without the full stop, comma or closing bracket of the sentence it stands in. */
        private fun trimmed(url: String): String {
            var end = url.length
            while (end > 0) {
                val c = url[end - 1]
                val stray = c in ENDS_A_SENTENCE || (c == ')' && url.substring(0, end).let { s -> s.count { it == ')' } > s.count { it == '(' } })
                if (!stray) break
                end--
            }
            return url.substring(0, end)
        }
    }
}
