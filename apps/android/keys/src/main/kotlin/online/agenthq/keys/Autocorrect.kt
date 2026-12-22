package online.agenthq.keys

import android.text.InputType

/** The word being typed: [text] as typed, and whether it opens a sentence (so a capital is expected). */
internal data class TypedWord(val text: String, val atSentenceStart: Boolean)

/** One entry in the suggestion strip. [text] is what replaces the word. */
internal data class Candidate(val text: String, val typed: Boolean)

internal data class Suggestions(val candidates: List<Candidate> = emptyList(), val autoCorrect: String? = null) {
    companion object {
        val None = Suggestions()
    }
}

internal const val LOOKBACK = 64
private const val MIN_WORD = 2
private const val MIN_AUTOCORRECT_WORD = 3
private const val DOMINANCE = 3
private const val SHOWN = 3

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
    return TypedWord(before.substring(start), atSentenceStart(before, start))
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
 * The strip for [word]: nothing for a word that is already right, or for a name or an acronym (a capital
 * anywhere but the start of a sentence, or a capital inside the word). Otherwise the typed word in
 * quotes first, then up to two corrections. [Suggestions.autoCorrect] is set only when the best one is
 * clearly better: one edit away, a word of three letters or more, and at least [DOMINANCE] times as
 * common as any other word one edit away.
 */
internal fun suggest(word: TypedWord, index: WordIndex): Suggestions {
    val text = word.text
    if (text.length < MIN_WORD) return Suggestions.None
    val first = text[0]
    if (text.drop(1).any { it.isUpperCase() }) return Suggestions.None
    if (first.isUpperCase() && !word.atSentenceStart) return Suggestions.None
    val lower = text.lowercase()
    if (index.contains(lower)) return Suggestions.None

    val matches = index.lookup(lower)
    val candidates = buildList {
        add(Candidate(text, typed = true))
        for (m in matches.take(SHOWN - 1)) add(Candidate(matchCase(text, m.word), typed = false))
    }
    val best = matches.firstOrNull()
    val clear = best != null && best.distance == 1 && text.length >= MIN_AUTOCORRECT_WORD &&
        matches.drop(1).none { it.distance == 1 && it.rank < (best.rank + 1) * DOMINANCE }
    return Suggestions(candidates, if (clear) candidates[1].text else null)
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
