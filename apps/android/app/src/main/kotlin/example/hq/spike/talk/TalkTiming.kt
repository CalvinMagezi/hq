package example.hq.spike.talk

/** Every wait of a talk on the phone in one place, so numbers measured on a real phone change values here and no code. */
data class TalkTiming(
    /** Quiet that closes a stretch of speech: its words are read then, and they say whether more is coming. */
    val pauseMs: Long = 300,
    /** Quiet after words that sound finished. */
    val finishedMs: Long = 300,
    /** Quiet after words that could be the end. */
    val maybeMs: Long = 750,
    /** Quiet after "and", "the" or a comma: the person is thinking. */
    val moreMs: Long = 1_800,
    /** The same three while the person thinks a plan through aloud: a full stop is then often only a pause. */
    val patientFinishedMs: Long = 1_000,
    val patientMaybeMs: Long = 1_600,
    val patientMoreMs: Long = 3_000,
    /** Speech needed before it counts: shorter is a click or a tap. */
    val speechMs: Long = 90,
    /** Sound from just before speech was noticed that is still heard, so a first word is whole. */
    val leadMs: Long = 450,
    /** On an open speaker the microphone hears the end of HQ's last word a moment after it was played. */
    val echoMs: Long = 250,
) {
    /** The quiet after which [text] is a whole turn. */
    fun quietAfter(text: String, patient: Boolean = false): Long {
        val finished = if (patient) patientFinishedMs else finishedMs
        val end = text.trimEnd()
        val last = end.takeLastWhile { it.isLetter() || it == '\'' }.lowercase()
        return when {
            end.endsWith('?') || end.endsWith('!') -> finished
            end.endsWith(',') || last in OPEN_ENDS -> if (patient) patientMoreMs else moreMs
            end.endsWith('.') -> finished
            else -> if (patient) patientMaybeMs else maybeMs
        }
    }

    companion object {
        /** Sound a second, everywhere the phone hears. */
        const val RATE = 16_000
        /** Samples in one frame: what the speech detector takes at a time (32 ms). */
        const val FRAME = 512

        /** Words English does not end on, and the noises of somebody who is thinking. */
        private val OPEN_ENDS = setOf(
            "a", "an", "the", "my", "your", "our", "their", "his", "its", "and", "or", "but", "so", "because", "if", "when", "while", "that", "which", "who",
            "of", "to", "for", "from", "with", "at", "by", "into", "about", "than", "as", "is", "are", "was", "were", "i", "we", "i'm", "i'll", "let's",
            "um", "uh", "er", "erm", "hmm", "like", "maybe", "also", "then",
        )

        fun hasWords(text: String): Boolean = text.any { it.isLetterOrDigit() }
    }
}
