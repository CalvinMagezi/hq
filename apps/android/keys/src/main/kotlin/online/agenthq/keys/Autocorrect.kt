package online.agenthq.keys

import online.agenthq.lexicon.WordIndex
import online.agenthq.lexicon.WordList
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
/** A wrong letter from across the keyboard is only trusted as a slip in a word with this many others around it. */
private const val MIN_FAR_WORD = 6
private const val DOMINANCE = 3.0
/** The same for a word that takes an odder slip to reach than the best one does. */
private const val FAR_DOMINANCE = 15.0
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

// What is typed without its apostrophe and is no word as it stands, so it is put right.
private val CONTRACTIONS = listOf(
    "ain't", "aren't", "can't", "could've", "couldn't", "didn't", "doesn't", "don't", "hadn't", "hasn't", "haven't",
    "he'd", "he's", "here's", "how's", "I'm", "I've", "isn't", "it'd", "it'll", "might've", "mustn't", "o'clock", "she's",
    "should've", "shouldn't", "that'll", "that's", "there's", "they'd", "they'll", "they're", "they've", "wasn't", "we've",
    "weren't", "what's", "when's", "where's", "who'd", "who's", "won't", "would've", "wouldn't", "y'all", "you'd", "you'll",
    "you're", "you've",
).associateBy { it.lowercase().replace("'", "") } + ("i" to "I")

// These are words without it too, so they are only offered.
private val MAYBE_CONTRACTIONS =
    listOf("he'll", "I'd", "I'll", "it's", "let's", "she'd", "she'll", "we'd", "we'll", "we're").associateBy { it.lowercase().replace("'", "") }

// Common misspellings that are more than one slip away from the right word, or as near to another one.
private val MISSPELLINGS = mapOf(
    "accomodation" to "accommodation", "collegue" to "colleague", "collegues" to "colleagues", "dissapear" to "disappear",
    "dissapoint" to "disappoint", "dissapointed" to "disappointed", "embarass" to "embarrass", "embarassed" to "embarrassed",
    "embarassing" to "embarrassing", "fourty" to "forty", "maintainance" to "maintenance", "noticable" to "noticeable",
    "peice" to "piece", "pronounciation" to "pronunciation", "recomend" to "recommend", "reccomend" to "recommend",
    "schedual" to "schedule", "seperately" to "separately", "tommorow" to "tomorrow", "tommorrow" to "tomorrow",
    "tomorow" to "tomorrow", "tounge" to "tongue", "usefull" to "useful", "wierd" to "weird",
)

/** What [typed] always stands for: the word with its apostrophe, the pronoun "I", a common misspelling put right. Or null. */
private fun alwaysMeans(typed: String): String? {
    val full = typed.lowercase().let { CONTRACTIONS[it] ?: MISSPELLINGS[it] } ?: return null
    return matchCase(typed, full).takeIf { it != typed }
}

/**
 * The strip for [word]. A word typed right shows longer words that start with it. A wrong one shows the typed
 * word in quotes, then corrections and completions. A name or an acronym (a capital anywhere but the start of
 * a sentence, or inside the word) is never corrected. [Suggestions.autoCorrect] is set only when the best
 * correction is clearly better: one edit away, common enough for the slip it takes ([Ranked.isLikelySlip]), and no
 * other word that is as likely a slip comes within [DOMINANCE] times as common.
 */
internal fun suggest(word: TypedWord, words: WordList, personal: Personal? = null): Suggestions {
    val text = word.text
    alwaysMeans(text)?.takeIf { personal?.knows(text) != true }?.let { fixed ->
        return Suggestions(listOf(Candidate(text, typed = true), Candidate(fixed, typed = false)), fixed)
    }
    if (text.length < MIN_WORD) return Suggestions.None
    val index = words.index
    val first = text[0]
    val lower = text.lowercase()
    val name = text.drop(1).any { it.isUpperCase() } || (first.isUpperCase() && !word.atSentenceStart)
    // The word as it is written, then one's own words, then the common ones.
    val whole = listOf(MAYBE_CONTRACTIONS[lower]?.takeUnless { name } ?: words.written(lower))
    val own = personal?.completions(lower, SHOWN).orEmpty()
    val longer = (whole + own + words.completions.of(lower, SHOWN).map(words::written))
        .map { matchCase(text, it) }.filter { it != text && it != lower }.distinct().take(SHOWN)
    if (name || index.contains(lower) || personal?.knows(lower) == true) {
        return if (longer.isEmpty()) Suggestions.None else Suggestions(longer.map { Candidate(it, typed = false) })
    }

    val matches = index.lookup(lower).map { Ranked(it, lower) }.sortedWith(compareBy({ it.distance }, { it.group }, { it.score }))
    val best = matches.firstOrNull()
    val clear = best != null && best.distance == 1 && best.isLikelySlip &&
        matches.drop(1).none { it.distance == 1 && best.isRivalledBy(it) }
    val corrections = matches.map { matchCase(text, words.written(it.word)) }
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

    /**
     * True when [typed] is likelier to be a slip for this word than a word the list does not hold: a name, slang, a
     * word from another language. The shorter the word and the odder the slip, the more common this one has to be.
     */
    val isLikelySlip = rank < when {
        typed.length < MIN_AUTOCORRECT_WORD || isPlural(typed, word) -> 0
        slip == 2 && (typed.length < MIN_FAR_WORD || typed[0] != word[0]) -> 0
        typed.length == 3 || typed[0] != word[0] -> 1_000
        typed.length == 4 -> 3_000
        slip == 2 -> 6_000
        typed.length == 5 -> 8_000
        else -> 12_000
    }
    val group = if (slip == 0) 0 else 1
    val score = ln(rank + RANK_FLOOR) + if (slip == 2) FAR_KEY else 0.0

    /** True when [other], sorted after this word, is too likely for this one to be typed unasked. */
    fun isRivalledBy(other: Ranked): Boolean =
        if (other.group == group) other.score - score < ln(DOMINANCE) else (other.rank + 1) * (if (other.slip == 2) FAR_DOMINANCE else DOMINANCE) < rank
}

/** "scoreboards" is not a slip for "scoreboard". */
private fun isPlural(typed: String, word: String) = typed.length == word.length + 1 && typed.endsWith('s') && typed.startsWith(word)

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
