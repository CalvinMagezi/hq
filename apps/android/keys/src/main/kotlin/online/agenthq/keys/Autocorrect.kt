package online.agenthq.keys

import online.agenthq.lexicon.WordIndex
import android.text.InputType
import kotlin.math.ln

/** The word being typed: [text] as typed, and whether it opens a sentence (so a capital is expected). */
internal data class TypedWord(val text: String, val atSentenceStart: Boolean)

/** One entry in the suggestion strip. [text] replaces the word, or with [next] is added after the last one. */
internal data class Candidate(val text: String, val typed: Boolean, val next: Boolean = false)

internal data class Suggestions(val candidates: List<Candidate> = emptyList(), val autoCorrect: String? = null) {
    companion object {
        val None = Suggestions()
    }
}

internal const val LOOKBACK = 64
private const val MIN_WORD = 2
private const val MIN_AUTOCORRECT_WORD = 3
private const val DOMINANCE = 3.0
// Keeps the very commonest words from swamping all others on rank alone.
private const val RANK_FLOOR = 50.0
private const val FAR_KEY = 1.6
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

// Letters only is all the letter page types, so these come back with their apostrophe. Words that are
// also words without it ("its", "were", "well", "id", "ill") are left out.
private val CONTRACTIONS = listOf(
    "aren't", "can't", "couldn't", "didn't", "doesn't", "don't", "hadn't", "hasn't", "haven't", "he'd", "here's",
    "I'm", "I've", "isn't", "it'll", "she's", "shouldn't", "that's", "there's", "they're", "they've", "wasn't",
    "weren't", "we've", "what's", "where's", "won't", "wouldn't", "you'd", "you'll", "you're", "you've",
).associateBy { it.lowercase().replace("'", "") } + ("i" to "I")

/** [typed] with its apostrophe, or the pronoun "I", or null. */
private fun contraction(typed: String): String? {
    val full = CONTRACTIONS[typed.lowercase()] ?: return null
    val cased = if (typed.length > 1 && typed.all { it.isUpperCase() }) {
        full.uppercase()
    } else if (typed.first().isUpperCase()) {
        full.replaceFirstChar { it.uppercase() }
    } else {
        full
    }
    return cased.takeIf { it != typed }
}

/**
 * The strip for [word]. A word typed right shows longer words that start with it. A wrong one shows the typed
 * word in quotes, then corrections and completions. A name or an acronym (a capital anywhere but the start of
 * a sentence, or inside the word) is never corrected. [Suggestions.autoCorrect] is set only when the best
 * correction is clearly better: one edit away, a word of three letters or more, and no other word that is as
 * likely a slip comes within [DOMINANCE] times as common.
 */
internal fun suggest(word: TypedWord, index: WordIndex, completions: Completions? = null, personal: Personal? = null): Suggestions {
    val text = word.text
    contraction(text)?.takeIf { personal?.knows(text) != true }?.let { fixed ->
        return Suggestions(listOf(Candidate(text, typed = true), Candidate(fixed, typed = false)), fixed)
    }
    if (text.length < MIN_WORD) return Suggestions.None
    val first = text[0]
    val lower = text.lowercase()
    val name = text.drop(1).any { it.isUpperCase() } || (first.isUpperCase() && !word.atSentenceStart)
    // One's own words first, as they are written, then the common ones.
    val own = personal?.completions(lower, SHOWN).orEmpty().map { matchCase(text, it) }
    val longer = (own + completions?.of(lower, SHOWN).orEmpty().map { matchCase(text, it) }).distinct().take(SHOWN)
    if (name || index.contains(lower) || personal?.knows(lower) == true) {
        return if (longer.isEmpty()) Suggestions.None else Suggestions(longer.map { Candidate(it, typed = false) })
    }

    val matches = index.lookup(lower).map { Ranked(it, lower) }.sortedWith(compareBy({ it.distance }, { it.group }, { it.score }))
    val best = matches.firstOrNull()
    val clear = best != null && best.distance == 1 && text.length >= MIN_AUTOCORRECT_WORD &&
        matches.drop(1).none { it.distance == 1 && best.isRivalledBy(it) }
    val corrections = matches.map { matchCase(text, it.word) }
    val offered = LinkedHashSet<String>().apply {
        // A word still being typed is likelier than one two mistakes away, so then completions lead.
        if (best?.distance == 1) add(corrections.first())
        longer.firstOrNull()?.let(::add)
        if (best?.distance != 1 && longer.isEmpty()) splitInTwo(lower, index)?.let { add(matchCase(text, it)) }
        addAll(corrections)
        addAll(longer)
    }.take(SHOWN - 1)
    if (offered.isEmpty()) return Suggestions(listOf(Candidate(text, typed = true)))
    val candidates = listOf(Candidate(text, typed = true)) + offered.map { Candidate(it, typed = false) }
    return Suggestions(candidates, if (clear) corrections.first() else null)
}

// A dropped or swapped letter comes before everything else one edit away: "helo" means "hello" even
// though "help" is far more common. Among the rest a common word wins, and a neighbouring key counts for it.
private class Ranked(match: WordIndex.Match, typed: String) {
    val word = match.word
    val rank = match.rank
    val distance = match.distance
    private val slip = if (distance == 1) slip(typed, word) else 0
    val group = if (slip == 0) 0 else 1
    val score = ln(rank + RANK_FLOOR) + if (slip == 2) FAR_KEY else 0.0

    /** True when [other], sorted after this word, is too likely for this one to be typed unasked. */
    fun isRivalledBy(other: Ranked): Boolean =
        if (other.group == group) other.score - score < ln(DOMINANCE) else (other.rank + 1) * DOMINANCE < rank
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
