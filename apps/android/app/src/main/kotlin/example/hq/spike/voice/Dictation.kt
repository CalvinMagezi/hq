package example.hq.spike.voice

/**
 * One piece of speech put into the words on the sheet. [text] is the whole box afterwards and [cursor] sits right after the
 * new words. [base] and [baseCursor] are the box as it was, so Undo can give it back exactly.
 */
data class Spliced(val text: String, val cursor: Int, val base: String, val baseCursor: Int)

/**
 * How dictated words join what is already written. The recogniser hands back words with no spaces around them; they start with a
 * capital only when they start a sentence, and a space goes in only where one is missing. Nothing here knows about Android: it is
 * plain text in, plain text out.
 */
object Dictation {
    /**
     * Puts [spoken] into [base] at [at] (the cursor), or in place of [base]'s text from [at] to [to] when a stretch was
     * selected. Spaces are added only where they are missing.
     */
    fun splice(base: String, at: Int, spoken: String, to: Int = at): Spliced {
        val from = at.coerceIn(0, base.length)
        val upTo = to.coerceIn(from, base.length)
        val before = base.substring(0, from)
        val after = base.substring(upTo)
        val said = spoken.trim()
        if (said.isEmpty()) return Spliced(before + after, from, base, upTo)
        val lead = if (before.isEmpty() || before.last().isWhitespace()) "" else " "
        val tidied = tidy(said)
        val seg = if (startsSentence(before)) capitalFirst(tidied) else tidied
        val trail = if (after.isEmpty() || after.first().isWhitespace() || after.first() in CLOSERS) "" else " "
        val text = before + lead + seg + trail + after
        return Spliced(text, before.length + lead.length + seg.length + trail.length, base, upTo)
    }

    /** True at the start of the box, after a full stop, question mark, exclamation mark or line break. */
    private fun startsSentence(before: String): Boolean {
        val tail = before.trimEnd(' ', '\t')
        if (tail.isEmpty()) return true
        return tail.last() in ENDS
    }

    /** The recogniser's own capitals are kept (names), except that a lone "i" is the pronoun. */
    private fun tidy(s: String): String = LONE_I.replace(s, "I")

    private fun capitalFirst(s: String): String = s.replaceFirstChar { it.titlecase() }

    private val ENDS = setOf('.', '?', '!', '\n')
    private val CLOSERS = setOf(',', '.', '?', '!', ';', ':', ')')
    private val LONE_I = Regex("""\bi\b""")
}

/** The pieces dictated since the sheet opened, newest last, so each Undo takes back one and typing in between ends the chain. */
class DictationLog(private val limit: Int = LIMIT) {
    private val pieces = ArrayList<Spliced>()

    val canUndo: Boolean get() = pieces.isNotEmpty()

    fun add(piece: Spliced) {
        pieces.add(piece)
        while (pieces.size > limit) pieces.removeAt(0)
    }

    /** The box is whatever it is now: if the owner changed it since the last piece went in, nothing can be undone safely. */
    fun matches(current: String) {
        if (pieces.isNotEmpty() && pieces.last().text != current) pieces.clear()
    }

    /** The box before the newest piece, or null when there is nothing to take back. */
    fun undo(current: String): Spliced? {
        matches(current)
        return if (pieces.isEmpty()) null else pieces.removeAt(pieces.size - 1)
    }

    fun clear() = pieces.clear()

    private companion object {
        const val LIMIT = 20
    }
}
