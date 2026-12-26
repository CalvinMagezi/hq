package online.agenthq.keys

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class EnglishFixesTest {
    private fun fixed(word: String, start: Boolean = false) = suggest(TypedWord(word, start), shippedWords).autoCorrect

    private fun reads(sentence: String) = phraseFix(sentence)?.let { sentence.removeSuffix(it.old) + it.new }

    @Test
    fun missingApostrophesComeBack() {
        for ((typed, meant) in listOf(
            "howre" to "how're", "howd" to "how'd", "howve" to "how've", "whyre" to "why're", "whered" to "where'd",
            "whatre" to "what're", "whatd" to "what'd", "whove" to "who've", "wholl" to "who'll", "therere" to "there're",
            "thered" to "there'd", "thatd" to "that'd", "thatve" to "that've", "neednt" to "needn't", "shant" to "shan't",
            "maam" to "ma'am",
        )) assertEquals(typed, meant, fixed(typed))
        assertEquals("How're", fixed("Howre", start = true))
    }

    @Test
    fun missedSpacesDaysAndAHeldShiftArePutRight() {
        for ((typed, meant) in listOf(
            "alot" to "a lot", "atleast" to "at least", "infact" to "in fact", "noone" to "no one", "calender" to "calendar",
            "monday" to "Monday", "december" to "December", "english" to "English", "THe" to "The", "WHat" to "What",
        )) assertEquals(typed, meant, fixed(typed))
        for (w in listOf("march", "may", "august", "PRs", "IDs", "TVs", "NASA", "UGx", "Monday")) assertNull(w, fixed(w))
    }

    @Test
    fun aNeighbourShowsTheSlip() {
        for ((typed, meant) in listOf(
            "its a" to "it's a",
            "I think its not" to "I think it's not",
            "Its going" to "It's going",
            "Were going" to "We're going",
            "ok. were not" to "ok. we're not",
            "so well see" to "so we'll see",
            "ill be" to "I'll be",
            "Ok ill send" to "Ok I'll send",
            "id like" to "I'd like",
            "lets go" to "let's go",
            "your welcome" to "you're welcome",
            "I hope your not" to "I hope you're not",
            "your going to" to "you're going to",
            "their is" to "there is",
            "I could of been" to "I could have been",
            "Should of known" to "Should have known",
            "more then the" to "more than the",
            "rather then wait" to "rather than wait",
            "and i'm" to "and I'm",
            "i know ill be" to "i know I'll be",
            "and Ill send" to "and I'll send",
        )) assertEquals(typed, meant, reads(typed))
    }

    @Test
    fun whatIsRightEitherWayIsLeftAsTyped() {
        for (sentence in listOf(
            "the dog and its tail", "its own", "its only", "its The",
            "we were going", "they were not", "If I were going", "The shops were done",
            "as well be", "did well see", "Well done",
            "he fell ill be", "she is very ill go", "the user id be",
            "he lets go", "it saves time and lets go",
            "thanks for your welcome", "what is your going", "bring your A game",
            "kind of been", "could of course", "the might of the",
            "tell me more then we", "back then the",
            "see Its a", "and ID be", "see www.its a", "a-its a", "its, a", "its  a", "so its. a",
        )) assertNull(sentence, reads(sentence))
    }

    @Test
    fun aWordOfOnesOwnByUseDoesNotHideASlipButTakingItBackDoes() {
        val personal = Personal { shippedWords.index.contains(it) }
        repeat(2) { personal.learn(null, "howre", midSentence = true) }
        assertEquals("how're", suggest(TypedWord("howre", false), shippedWords, personal).autoCorrect)
        assertEquals(emptyList<String>(), suggest(TypedWord("howr", false), shippedWords, personal).candidates.map { it.text }.filter { it == "howre" })
        personal.keep("howre", midSentence = false)
        assertNull(suggest(TypedWord("howre", false), shippedWords, personal).autoCorrect)
        val again = Personal { shippedWords.index.contains(it) }.apply { load(personal.save()) }
        assertNull(suggest(TypedWord("howre", false), shippedWords, again).autoCorrect)
        again.forget()
        assertEquals("", again.save())
    }
}
