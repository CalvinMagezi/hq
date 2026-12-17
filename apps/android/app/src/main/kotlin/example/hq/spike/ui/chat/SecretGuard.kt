package example.hq.spike.ui.chat

import kotlin.math.ln

/**
 * The paste guard: spots something shaped like a credential in the text about to be sent. Mirrors
 * `secretGuard.ts` on the web (keep the two lists in step). It reads only this draft, on this phone.
 */
object SecretGuard {
    /** The span of the draft that looks like a secret. [start] is inclusive, [end] exclusive. */
    data class Finding(val start: Int, val end: Int)

    private val prefixed = listOf(
        Regex("""\bsk-[A-Za-z0-9_-]{20,}"""),
        Regex("""\b[spr]k_(?:live|test)_[A-Za-z0-9]{16,}"""),
        Regex("""\bgh[pousr]_[A-Za-z0-9]{30,}"""),
        Regex("""\bgithub_pat_[A-Za-z0-9_]{30,}"""),
        Regex("""\bxox[abprs]-[A-Za-z0-9-]{10,}"""),
        Regex("""\bAKIA[0-9A-Z]{16}\b"""),
        Regex("""\bAIza[0-9A-Za-z_-]{35}\b"""),
        Regex("""\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}"""),
        // The whole PEM block, or the header and its base64 lines when the paste was cut before END.
        Regex("""-----BEGIN [A-Z ]*PRIVATE KEY-----(?:[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----|(?:\r?\n[A-Za-z0-9+/=]+)*)"""),
    )
    private val assignment = Regex("""\b[A-Z0-9_]*(?:API_?KEY|TOKEN|SECRET|PASSWORD|PASSWD)\b["']?\s*[:=]\s*["']?([^\s"']{8,})""", RegexOption.IGNORE_CASE)
    private val bareToken = Regex("""[A-Za-z0-9_+/=-]{32,}""")

    /** The pieces of a long hyphenated name (`Topics-Design-and-Build-Spec-2026-12-04`): a plain or capitalised word, or a short number such as `2026` or `Q3`. */
    private val nameWord = Regex("""[A-Z]?[a-z]+""")
    private val nameNumber = Regex("""[A-Za-z]?\d{1,4}""")
    private val nameJoiners = Regex("""[-_/+=]+""")

    /** A value after `KEY=` must look like a credential, so `token: expired` and `max_tokens: 4096` pass. */
    private const val ASSIGNED_VALUE_MIN = 12
    private const val BARE_TOKEN_MIN_ENTROPY = 3.5
    private const val NAME_WORD_MIN = 3
    private const val NAME_WORDS_MIN = 3

    /** Every credential-shaped piece of [text], in order, with overlapping spans merged. */
    fun findAll(text: String): List<Finding> {
        val found = mutableListOf<Finding>()
        for (re in prefixed) re.findAll(text).forEach { found += Finding(it.range.first, it.range.last + 1) }
        for (m in assignment.findAll(text)) {
            val value = m.groups[1] ?: continue
            if (value.value.length >= ASSIGNED_VALUE_MIN && value.value.any(Char::isDigit) && value.value.any(Char::isLetter)) {
                found += Finding(value.range.first, value.range.last + 1)
            }
        }
        for (m in bareToken.findAll(text)) {
            val start = m.range.first
            val end = m.range.last + 1
            val overlapsNamed = found.any { start < it.end && it.start < end }
            if (looksRandom(m.value) && !looksLikeName(m.value) && !overlapsNamed && !insideAddress(text, start, end)) found += Finding(start, end)
        }
        val merged = mutableListOf<Finding>()
        for (f in found.sortedWith(compareBy({ it.start }, { -it.end }))) {
            val last = merged.lastOrNull()
            if (last != null && f.start < last.end) merged[merged.lastIndex] = Finding(last.start, maxOf(last.end, f.end)) else merged += f
        }
        return merged
    }

    /** The first credential-shaped piece of [text], or null. Ordinary prose, ids, hashes and paths pass. */
    fun find(text: String): Finding? = findAll(text).firstOrNull()

    /** The draft with the found secret taken out, so the rest of the message can still be sent. */
    fun without(text: String, found: Finding, placeholder: String): String = text.substring(0, found.start) + placeholder + text.substring(found.end)

    /** The draft with every secret taken out, last first so earlier offsets stay valid. */
    fun withoutAll(text: String, placeholder: String): String =
        findAll(text).asReversed().fold(text) { out, f -> without(out, f, placeholder) }

    /** The draft after "Ask HQ for a secret card": secrets removed, the request added once. */
    fun withCardRequest(text: String, placeholder: String, request: String): String {
        val cleaned = withoutAll(text, placeholder)
        return if (cleaned.contains(request)) cleaned else cleaned + "\n\n" + request
    }

    private fun looksRandom(v: String): Boolean =
        v.any { it in 'a'..'z' } && v.any { it in 'A'..'Z' } && v.any(Char::isDigit) && entropy(v) >= BARE_TOKEN_MIN_ENTROPY

    /** A note title or file name written with hyphens: at least three real words and nothing else in it that is not a word or a short number. */
    private fun looksLikeName(v: String): Boolean {
        val parts = v.split(nameJoiners).filter { it.isNotEmpty() }
        return parts.count { it.length >= NAME_WORD_MIN && nameWord.matches(it) } >= NAME_WORDS_MIN && parts.all { nameWord.matches(it) || nameNumber.matches(it) }
    }

    private fun entropy(v: String): Double {
        val n = v.length.toDouble()
        return v.groupingBy { it }.eachCount().values.sumOf { c -> -(c / n) * (ln(c / n) / ln(2.0)) }
    }

    /** True inside a URL or a file name, where long mixed-case runs are ordinary. */
    private fun insideAddress(text: String, start: Int, end: Int): Boolean {
        val before = if (start > 0) text[start - 1] else ' '
        val after = if (end < text.length) text[end] else ' '
        // A trailing dot ends a sentence unless an identifier character follows it (`host.example`, `key.pem`).
        val next = if (end + 1 < text.length) text[end + 1] else ' '
        val dotContinues = after == '.' && (next in 'a'..'z' || next in 'A'..'Z' || next in '0'..'9')
        return before == '.' || dotContinues || text.substring(maxOf(0, start - 3), start) == "://"
    }
}
