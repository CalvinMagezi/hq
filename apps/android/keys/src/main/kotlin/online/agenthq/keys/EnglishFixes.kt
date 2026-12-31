package online.agenthq.keys

/*
 * The small slips of everyday English: an apostrophe left out, two words run together, a held shift key, and
 * words that are only wrong beside the ones around them ("its a", "could of"). Fixed lists, all on the phone.
 */

// What is typed without its apostrophe and is no word as it stands, so it is put right.
private val CONTRACTIONS = listOf(
    "ain't", "aren't", "can't", "could've", "couldn't", "didn't", "doesn't", "don't", "hadn't", "hasn't", "haven't",
    "he'd", "he's", "here's", "how'd", "how're", "how's", "how've", "I'm", "I've", "isn't", "it'd", "it'll", "ma'am",
    "might've", "mightn't", "mustn't", "needn't", "o'clock", "shan't", "she's", "should've", "shouldn't", "that'd",
    "that'll", "that's", "that've", "there'd", "there'll", "there're", "there's", "there've", "they'd", "they'll",
    "they're", "they've", "this'll", "wasn't", "we've", "weren't", "what'd", "what'll", "what're", "what's", "what've",
    "when's", "where'd", "where're", "where's", "where've", "who'd", "who'll", "who's", "who've", "why'd", "why're",
    "won't", "would've", "wouldn't", "y'all", "you'd", "you'll", "you're", "you've",
).associateBy { it.lowercase().replace("'", "") } + ("i" to "I")

// These are words without it too, so they are only offered.
internal val MAYBE_CONTRACTIONS = listOf(
    "he'll", "I'd", "I'll", "it's", "let's", "she'd", "she'll", "we'd", "we'll", "we're", "why's",
).associateBy { it.lowercase().replace("'", "") }

// Common misspellings that are more than one slip away from the right word, or as near to another one, or that
// the word list holds although nobody means them.
private val MISSPELLINGS = mapOf(
    "accomodation" to "accommodation", "collegue" to "colleague", "collegues" to "colleagues", "dissapear" to "disappear",
    "dissapoint" to "disappoint", "dissapointed" to "disappointed", "embarass" to "embarrass", "embarassed" to "embarrassed",
    "embarassing" to "embarrassing", "fourty" to "forty", "maintainance" to "maintenance", "noticable" to "noticeable",
    "peice" to "piece", "pronounciation" to "pronunciation", "recomend" to "recommend", "reccomend" to "recommend",
    "schedual" to "schedule", "seperately" to "separately", "tommorow" to "tomorrow", "tommorrow" to "tomorrow",
    "tomorow" to "tomorrow", "tounge" to "tongue", "usefull" to "useful", "wierd" to "weird",
    "calender" to "calendar", "wether" to "whether",
    "beautifull" to "beautiful", "dilema" to "dilemma", "grammer" to "grammar", "happend" to "happened", "lisence" to "licence",
    "publically" to "publicly", "truely" to "truly", "tryed" to "tried", "untill" to "until", "whith" to "with",
    // A missed space.
    "abit" to "a bit", "alot" to "a lot", "aswell" to "as well", "atleast" to "at least", "eventhough" to "even though",
    "everytime" to "every time", "incase" to "in case", "infact" to "in fact", "inorder" to "in order",
    "noone" to "no one", "ofcourse" to "of course", "thankyou" to "thank you",
)

// Always written with a capital. "march", "may" and "august" are ordinary words too, so they are not here.
private val PROPER = listOf(
    "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday", "January", "February", "April",
    "June", "July", "September", "October", "November", "December", "English",
).associateBy { it.lowercase() }

/**
 * What [typed] always stands for: the word with its apostrophe, the pronoun "I", a common misspelling put right,
 * a day or a month with its capital. Or null.
 */
internal fun alwaysMeans(typed: String): String? {
    val full = typed.lowercase().let { CONTRACTIONS[it] ?: MISSPELLINGS[it] ?: PROPER[it] } ?: return null
    return matchCase(typed, full).takeIf { it != typed }
}

/**
 * "THe" for "The": shift held a moment too long. [rank] is the lowercased word's place in the list, -1 when it
 * is not there. Short plurals of initials ("PRs", "IDs") are left alone.
 */
internal fun heldShift(typed: String, rank: (String) -> Int): String? {
    if (typed.length < 3 || !typed[0].isUpperCase() || !typed[1].isUpperCase()) return null
    if (!typed.drop(2).all { it.isLowerCase() }) return null
    val lower = typed.lowercase()
    if (typed.length == 3 && lower.endsWith('s')) return null
    if (rank(lower) !in 0 until HELD_SHIFT_RANK) return null
    return lower.replaceFirstChar { it.uppercase() }
}

private const val HELD_SHIFT_RANK = 5_000

/** The words at the end of the text, [old], that read better as [new]. */
internal data class PhraseFix(val old: String, val new: String)

/** A word at the end of the text and where it starts. [lead] is the word before it, "" when it opens a clause, null when unknown. */
private class Spoken(val text: String, val start: Int, var lead: String? = null) {
    val lower = text.lowercase()
}

private const val CLAUSE_END = ".!?,;:\n"
private const val CLAUSE_OPENERS = "([{\"“‘«"

// The last words before the cursor that are divided by single spaces and nothing else, oldest first.
private fun lastWords(before: CharSequence, most: Int): List<Spoken> {
    val found = ArrayDeque<Spoken>()
    var end = before.length
    while (found.size < most) {
        var start = end
        while (start > 0 && (before[start - 1].isLetter() || before[start - 1] == '\'')) start--
        if (start == end) break
        // Stuck to a digit, a slash or a hyphen: not a word of a sentence.
        if (start > 0 && !before[start - 1].isWhitespace() && before[start - 1] !in CLAUSE_OPENERS) break
        found.addFirst(Spoken(before.substring(start, end), start))
        if (start < 2 || before[start - 1] != ' ') break
        end = start - 1
    }
    val first = found.firstOrNull() ?: return found
    var i = first.start - 1
    while (i >= 0 && (before[i] == ' ' || before[i] in CLAUSE_OPENERS)) i--
    first.lead = if (i < 0 || before[i] in CLAUSE_END) "" else null
    for (n in 1 until found.size) found[n].lead = found[n - 1].lower
    return found
}

private val SMALL_I = setOf("i'm", "i'll", "i've", "i'd")

private val AFTER_ITS = setOf("a", "an", "the", "not", "been", "going", "gonna", "so", "too", "just", "really", "ok", "okay", "fine", "me")
private val AFTER_WERE = setOf("going", "gonna", "not", "done", "still")
private val AFTER_WELL = setOf("be", "see", "talk", "meet", "get", "chat", "send", "call", "sort", "check")
private val AFTER_ILL = setOf(
    "ask", "be", "bring", "buy", "call", "check", "come", "confirm", "do", "finish", "fix", "get", "give", "go", "have",
    "join", "let", "look", "make", "need", "pay", "pick", "ping", "reach", "see", "send", "share", "show", "start",
    "take", "talk", "tell", "text", "try", "update",
)
private val AFTER_ID = setOf("appreciate", "be", "like", "love", "prefer", "rather", "say")
private val AFTER_LETS = setOf("add", "chat", "check", "do", "fix", "get", "go", "have", "just", "keep", "look", "make", "meet", "not", "say", "see", "start", "talk", "try")
private val AFTER_YOUR = setOf("a", "an", "the", "not", "gonna")

// The words that can stand just before "I'll" or "I'd" without making "ill" or "id" the thing meant.
private val JOINERS = setOf(
    "", "also", "and", "but", "hey", "hope", "maybe", "no", "ok", "okay", "so", "sure", "then", "think", "well", "yeah", "yes",
)
private val ILL_LEADS = JOINERS + setOf("actually", "because", "cos", "guess", "if", "know", "later", "now", "thanks", "today", "tomorrow", "when")
private val WERE_LEADS = setOf("", "because", "but", "cos", "hey", "hope", "no", "ok", "okay", "so", "think", "yes")
private val WELL_LEADS = setOf("", "hope", "no", "ok", "okay", "so", "sure", "then", "think", "yes")
private val LETS_LEADS = setOf("", "but", "hey", "no", "now", "ok", "okay", "so", "then", "yeah", "yes")
private val WELCOME_LEADS = setOf("", "and", "haha", "lol", "no", "oh", "ok", "okay", "yes")

private val MODALS = setOf("could", "might", "must", "should", "would")
private val COMPARED = setOf("less", "more", "other", "rather")
private val NOT_AFTER_THAN = setOf("i", "i'll", "let", "lets", "let's", "we", "we'll", "you")
private val BE = setOf("are", "is", "was", "were")

/**
 * A fix that only shows once the next word is there. [before] ends with that word, just finished, and at most
 * the words from the slip to the cursor change. Only pairs that are wrong far more often than not are here:
 * "we were going" and "the dog wagged its tail" stay as they are.
 */
internal fun phraseFix(before: CharSequence): PhraseFix? {
    // One more than a rule reads, so the earliest of them still knows what stands before it.
    val words = lastWords(before, 4)
    val last = words.lastOrNull() ?: return null
    if (last.text in SMALL_I) return PhraseFix(last.text, "I" + last.text.drop(1))
    if (words.size < 2) return null
    val word = words[words.size - 2]
    fun from(first: Spoken, new: String) = PhraseFix(before.substring(first.start), new)

    // A capital on the next word means a title or a name ("your The Office box set").
    if (last.text != last.lower) return null

    if (words.size >= 3) {
        val first = words[words.size - 3]
        if (word.lower == "of" && first.lower in MODALS && last.lower != "course" && first.lead != "the" && first.lead != "a") {
            val have = if (first.text.length > 1 && first.text == first.text.uppercase()) "HAVE" else "have"
            return from(first, "${first.text} $have ${last.text}")
        }
        if (first.lower == "your" && word.lower == "going" && last.lower == "to") {
            return from(first, "${matchCase(first.text, "you're")} ${word.text} ${last.text}")
        }
    }

    // A capital in the middle of a sentence is a name or a title, except on "Ill" and "Id", where it is the "I".
    val meantAsI = word.lower == "ill" || (word.lower == "id" && word.text != "ID")
    if (word.text != word.lower && word.lead != "" && !meantAsI && word.text.any { it.isLowerCase() }) return null
    if (word.text == "ID") return null

    val lead = word.lead
    val new = when (word.lower) {
        "its" -> "it's".takeIf { last.lower in AFTER_ITS }
        "were" -> "we're".takeIf { last.lower in AFTER_WERE && lead in WERE_LEADS }
        "well" -> "we'll".takeIf { last.lower in AFTER_WELL && lead in WELL_LEADS }
        "ill" -> "I'll".takeIf { last.lower in AFTER_ILL && lead in ILL_LEADS }
        "id" -> "I'd".takeIf { last.lower in AFTER_ID && lead in JOINERS }
        "lets" -> "let's".takeIf { last.lower in AFTER_LETS && lead in LETS_LEADS }
        "your" -> "you're".takeIf { last.lower in AFTER_YOUR || (last.lower == "welcome" && lead in WELCOME_LEADS) }
        "their" -> "there".takeIf { last.lower in BE }
        "then" -> "than".takeIf { lead in COMPARED && last.lower !in NOT_AFTER_THAN }
        else -> null
    } ?: return null
    return from(word, "${matchCase(word.text, new)} ${last.text}")
}
