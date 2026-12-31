package online.agenthq.keys

import online.agenthq.lexicon.WordIndex
import online.agenthq.lexicon.WordList
import android.text.InputType

/**
 * The word being typed: [text] as typed, whether it opens a sentence (so a capital is expected), and the word
 * [previous] to it in the same sentence, lowercase.
 */
internal data class TypedWord(val text: String, val atSentenceStart: Boolean, val previous: String? = null)

/** One entry in the suggestion strip. [text] replaces the word, or with [next] is added after the last one. */
internal data class Candidate(val text: String, val typed: Boolean, val next: Boolean = false)

internal data class Suggestions(val candidates: List<Candidate> = emptyList(), val autoCorrect: String? = null) {
    companion object {
        val None = Suggestions()
    }
}

internal const val LOOKBACK = 64
private const val MIN_WORD = 2
private const val SHOWN = 3
private const val SPLIT_RANK = 3_000

private const val OPENERS = "([{\"“‘«"
private const val SENTENCE_END = ".!?"
private const val SEPARATORS = ",.;:!?)]}\""

/** Fields where a suggestion strip and autocorrect make sense: plain, short and long text. */
internal fun suggestionsAllowed(inputType: Int): Boolean {
    if (inputType and InputType.TYPE_MASK_CLASS != InputType.TYPE_CLASS_TEXT) return false
    if (inputType and InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS != 0) return false
    return when (inputType and InputType.TYPE_MASK_VARIATION) {
        InputType.TYPE_TEXT_VARIATION_NORMAL,
        InputType.TYPE_TEXT_VARIATION_SHORT_MESSAGE,
        InputType.TYPE_TEXT_VARIATION_LONG_MESSAGE,
        InputType.TYPE_TEXT_VARIATION_EMAIL_SUBJECT,
        InputType.TYPE_TEXT_VARIATION_WEB_EDIT_TEXT -> true
        else -> false
    }
}

/** A key that ends a word: a space or closing punctuation. An apostrophe and a hyphen stay inside a word. */
internal fun endsWord(char: Char): Boolean = char.isWhitespace() || char in SEPARATORS

/**
 * Reads the word that ends at the cursor out of the text before it, or null when it is not something to
 * correct: it has digits, an apostrophe or an accent, it is stuck to other characters (a url, an email,
 * a hyphenated or dotted run), or it is a single letter.
 */
internal fun typedWordBefore(before: CharSequence): TypedWord? {
    var start = before.length
    while (start > 0 && before[start - 1].isLetterOrDigit()) start--
    val length = before.length - start
    if (length == 0 || length > WordIndex.MAX_WORD) return null
    for (i in start until before.length) if (before[i] !in 'a'..'z' && before[i] !in 'A'..'Z') return null
    if (start > 0) {
        val glue = before[start - 1]
        if (!glue.isWhitespace() && glue !in OPENERS) return null
        // The apostrophe case ("don't") sits right before the word and is not an opener, so it is out.
    }
    val opens = atSentenceStart(before, start)
    val previous = if (opens) null else previousWord(before.subSequence(0, start))?.lowercase()
    return TypedWord(before.substring(start), opens, previous)
}

private fun atSentenceStart(before: CharSequence, wordStart: Int): Boolean {
    var i = wordStart - 1
    var sawBreak = false
    while (i >= 0 && (before[i].isWhitespace() || before[i] in OPENERS)) {
        if (before[i] == '\n') sawBreak = true
        i--
    }
    if (i < 0) return before.length < LOOKBACK || sawBreak
    return sawBreak || before[i] in SENTENCE_END
}

/** Capital pattern of [typed] applied to a lowercase [word]: "Teh" gives "The", "TEH" gives "THE". */
internal fun matchCase(typed: String, word: String): String = when {
    typed.length > 1 && typed.all { it.isUpperCase() } -> word.uppercase()
    typed.first().isUpperCase() -> word.replaceFirstChar { it.uppercase() }
    else -> word
}

/**
 * The strip for [word]. A word typed right shows longer words that start with it. A wrong one shows the typed
 * word in quotes, then corrections and completions. A name or an acronym (a capital anywhere but the start of
 * a sentence, or inside the word) is never corrected, apart from a held shift key ("THe"). [Suggestions.autoCorrect]
 * is set only when the best correction is clearly likelier than both the word as typed and every other ([Reading]).
 */
internal fun suggest(word: TypedWord, words: WordList, personal: Personal? = null, english: English = English.None): Suggestions {
    val text = word.text
    // These are slips however often they have been typed: only taking one back makes it a word of one's own.
    (alwaysMeans(text) ?: heldShift(text, words.index::rankOf))?.takeUnless { personal?.meant(text) == true }?.let { fixed ->
        return Suggestions(listOf(Candidate(text, typed = true), Candidate(fixed, typed = false)), fixed)
    }
    if (text.length < MIN_WORD) return Suggestions.None
    val index = words.index
    val first = text[0]
    val lower = text.lowercase()
    val name = text.drop(1).any { it.isUpperCase() } || (first.isUpperCase() && !word.atSentenceStart)
    // The word as it is written, then one's own words, then the common ones.
    val whole = listOf(MAYBE_CONTRACTIONS[lower]?.takeUnless { name } ?: words.written(lower))
    val own = personal?.completions(lower, SHOWN).orEmpty().filter { alwaysMeans(it) == null }
    val longer = (whole + own + words.completions.of(lower, SHOWN).map(words::written))
        .map { matchCase(text, it) }.filter { it != text && it != lower }.distinct().take(SHOWN)
    val asTyped = if (longer.isEmpty()) Suggestions.None else Suggestions(longer.map { Candidate(it, typed = false) })
    if (name || index.contains(lower) || personal?.meant(lower) == true) return asTyped

    val reading = Reading.of(word, words, personal, english)
    // A word picked up from use is left alone, unless it is plainly a slip for one of the very commonest words:
    // one that went uncorrected twice would otherwise be taken for a word of one's own for good.
    if (personal?.knows(lower) == true && !reading.slipForACommonWord) return asTyped

    val corrections = reading.best.map { matchCase(text, words.written(it.word)) }
    val offered = LinkedHashSet<String>().apply {
        // A word still being typed is likelier than one two mistakes away, so then completions lead.
        if (reading.best.firstOrNull()?.near == true) add(corrections.first())
        longer.firstOrNull()?.let(::add)
        if (reading.best.firstOrNull()?.near != true && longer.isEmpty()) splitInTwo(lower, index)?.let { add(matchCase(text, it)) }
        addAll(corrections)
        addAll(longer)
    }.take(SHOWN - 1)
    if (offered.isEmpty()) return Suggestions(listOf(Candidate(text, typed = true)))
    val candidates = listOf(Candidate(text, typed = true)) + offered.map { Candidate(it, typed = false) }
    return Suggestions(candidates, reading.sure?.let { matchCase(text, words.written(it)) })
}

/** Two common words run together ("thankyou"), when the space was missed. */
private fun splitInTwo(typed: String, index: WordIndex): String? {
    var best: String? = null
    var bestRank = SPLIT_RANK
    for (cut in 1 until typed.length) {
        val left = typed.substring(0, cut)
        val right = typed.substring(cut)
        if ((left.length == 1 && left != "a" && left != "i") || right.length < 2) continue
        val a = index.rankOf(left)
        val b = index.rankOf(right)
        if (a < 0 || b < 0 || maxOf(a, b) >= bestRank) continue
        bestRank = maxOf(a, b)
        best = (if (left == "i") "I" else left) + " " + right
    }
    return best
}

/** What the strip above the keys shows. [visible] is false in fields that take no suggestions. */
internal data class Strip(
    val visible: Boolean,
    val candidates: List<Candidate> = emptyList(),
    val autoCorrect: String? = null,
) {
    companion object {
        val Off = Strip(visible = false)
    }
}
