package example.hq.spike.talk

/** Turns sound into words, one stretch of speech at a time. */
interface TalkEars {
    /** Takes the next sound and gives the words so far. */
    fun hear(sound: FloatArray): String
    /** The stretch is over: all of its words. */
    fun finish(): String
    /** Forgets everything heard, ready for the next stretch. */
    fun fresh()
}

/** Tells speech from everything else: how likely it is that somebody speaks in this frame, 0 to 1. */
interface SpeechDetector {
    fun chance(frame: FloatArray): Float
    fun fresh()
}

/** What came of a frame. */
sealed interface Turned {
    data class Partial(val text: String) : Turned
    /** A turn is over. The person stopped speaking at [endedMs]. */
    data class Heard(val turn: Long, val text: String, val endedMs: Long) : Turned
    /** They were not finished after all: [turn] is to be forgotten. */
    data class Resumed(val turn: Long) : Turned
    /** Somebody spoke while HQ did: hold its sound until it is clear whether these are words. */
    data object Hold : Turned
    /** They were not words. Go on. */
    data object Release : Turned
    /** The person cut in. */
    data object CutIn : Turned
}

/**
 * When the person has started, paused, finished or cut in: the rules of `crates/hq-talk/src/turns.rs`, for a small phone. The
 * computer listens to how a sentence ends; the phone's recogniser gives its last words only once a stretch is closed, so here every
 * pause closes the stretch and the words themselves say how long to wait for more ([TalkTiming.quietAfter]).
 *
 * Somebody who goes on before HQ is heard was not finished: their words are joined and the answer on its way is dropped.
 */
class TalkTurns(private val ears: TalkEars, private val speech: SpeechDetector, private val timing: TalkTiming = TalkTiming()) {
    private enum class Hq { Quiet, Thinking, Sounding, Held }

    private var hq = Hq.Quiet
    private var turn = 0L
    private val lead = FloatArray((timing.leadMs * TalkTiming.RATE / 1000).toInt())
    /** Samples of [lead] that hold sound, counted from its end. */
    private var led = 0
    /** Words of the turn from the stretches that are closed. */
    private var kept = ""
    /** The words of the last turn, in case the person goes on. */
    private var last = ""
    private var shown = ""
    /** A stretch of speech is open. */
    private var talking = false
    private var speechFor = 0L
    private var spokeAt = 0L
    /** Whether the microphone hears HQ's own voice (an open speaker). Then nothing is listened to while HQ talks. */
    var hearsItself = true
    /** The person thinks aloud, so a pause is given longer. */
    var patient = false

    /** Whether HQ may start to speak by itself: nobody is speaking, or half way through a turn. */
    val free: Boolean get() = hq == Hq.Quiet && !talking && kept.isEmpty()

    /** The first sound of a reply has left the speaker. */
    fun hqSounds() {
        hq = Hq.Sounding
        last = ""
    }

    /** HQ has said all it had to say, or was told to be quiet. */
    fun hqIsDone() {
        val sounded = hq == Hq.Sounding || hq == Hq.Held
        hq = Hq.Quiet
        // What the microphone caught of HQ's own last words is not the person's turn.
        if (sounded) forget()
    }

    /** Forgets the turn under way, for a microphone that is muted. */
    fun forget() {
        ears.fresh()
        speech.fresh()
        kept = ""
        shown = ""
        talking = false
        speechFor = 0
        led = 0
    }

    /** Takes the next frame, whose last sample was caught at [atMs]. */
    fun frame(frame: FloatArray, atMs: Long): List<Turned> {
        if (hearsItself && (hq == Hq.Sounding || hq == Hq.Held)) return emptyList()
        val out = ArrayList<Turned>(2)
        remember(frame)
        val chance = speech.chance(frame)
        if (chance >= if (talking) STILL else STARTS) {
            spokeAt = atMs
            speechFor += FRAME_MS
        } else if (!talking) {
            speechFor = 0
        }
        if (!talking && speechFor >= timing.speechMs) open(out) else if (talking) listen(ears.hear(frame), out)
        if (talking && atMs - spokeAt >= timing.pauseMs) close(out)
        if (!talking && kept.isNotEmpty() && hq == Hq.Quiet && atMs - spokeAt >= timing.quietAfter(kept, patient)) {
            turn += 1
            hq = Hq.Thinking
            last = kept
            kept = ""
            shown = ""
            out += Turned.Heard(turn, last, spokeAt)
        }
        return out
    }

    /** Speech began: hears it from just before it was noticed, so the first word is whole. */
    private fun open(out: MutableList<Turned>) {
        talking = true
        when (hq) {
            Hq.Thinking -> {
                kept = last
                hq = Hq.Quiet
                out += Turned.Resumed(turn)
            }
            Hq.Sounding -> {
                hq = Hq.Held
                out += Turned.Hold
            }
            Hq.Quiet, Hq.Held -> Unit
        }
        listen(ears.hear(lead.copyOfRange(lead.size - led, lead.size)), out)
    }

    private fun listen(words: String, out: MutableList<Turned>) {
        if (hq == Hq.Held && TalkTiming.hasWords(words)) cutIn(out)
        show(joined(words), out)
    }

    private fun close(out: MutableList<Turned>) {
        talking = false
        speechFor = 0
        val words = ears.finish()
        ears.fresh()
        if (TalkTiming.hasWords(words)) {
            kept = joined(words)
            if (hq == Hq.Held) cutIn(out)
            show(kept, out)
        } else if (hq == Hq.Held) {
            // A cough, a door, a car. HQ goes on.
            hq = Hq.Sounding
            out += Turned.Release
        }
    }

    private fun cutIn(out: MutableList<Turned>) {
        hq = Hq.Quiet
        out += Turned.CutIn
    }

    private fun show(text: String, out: MutableList<Turned>) {
        if (hq != Hq.Quiet || text == shown) return
        shown = text
        out += Turned.Partial(text)
    }

    private fun joined(words: String) = "$kept ${words.trim()}".trim()

    private fun remember(frame: FloatArray) {
        val n = minOf(frame.size, lead.size)
        System.arraycopy(lead, n, lead, 0, lead.size - n)
        System.arraycopy(frame, frame.size - n, lead, lead.size - n, n)
        led = minOf(lead.size, led + n)
    }

    private companion object {
        const val FRAME_MS = TalkTiming.FRAME * 1000L / TalkTiming.RATE
        /** The chance at which speech begins, and the lower one at which it goes on. */
        const val STARTS = 0.5f
        const val STILL = 0.35f
    }
}
