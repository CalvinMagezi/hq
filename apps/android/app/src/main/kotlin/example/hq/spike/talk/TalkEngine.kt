package example.hq.spike.talk

import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.atomic.AtomicLong
import kotlin.math.log10
import kotlin.math.sqrt

/** Anything that can say a line. */
interface TalkVoice {
    val rate: Int
    /** Gives the sound of [text] to [take], whole or piece by piece as it is made. Stops once [wanted] or [take] says no. */
    fun say(text: String, wanted: () -> Boolean, take: (FloatArray) -> Boolean)
    fun close() = Unit
}

/**
 * Hears, decides whose turn it is, and speaks: `apps/voice/src/engine.rs` for the phone. The microphone's thread brings [sound], the
 * speaker's thread takes [fill], the socket brings [command], and a thread of its own makes the voice. Nothing here is Android, so
 * tests run it on recorded speech.
 */
class TalkEngine(
    private val turns: TalkTurns,
    private val voice: TalkVoice,
    private val timing: TalkTiming = TalkTiming(),
    private val clock: () -> Long,
    private val tell: (TalkEvent) -> Unit,
) {
    private sealed interface Line {
        data class Say(val reply: Long, val text: String, val aloud: String, val epoch: Long) : Line
        data class End(val reply: Long, val epoch: Long) : Line
        data object Stop : Line
    }

    /** Where the time of the answer under way has gone so far. */
    private class Waiting(val turn: Long, val ended: Long, val known: Long, val words: Long) {
        var part = 0L
    }

    private val lock = Any()
    private val playing = TalkPlaying()
    private val lines = LinkedBlockingQueue<Line>()
    /** Goes up whenever everything still to be said is dropped, so a line being made knows. */
    private val epoch = AtomicLong()
    private var waiting: Waiting? = null
    /** The reply being made or heard. */
    private var reply: Long? = null
    private var sounding = false
    private var refused: Long? = null
    private var earbuds = false
    private var muted = false
    private var deafUntil = 0L
    private var rest = FloatArray(0)
    private val began = clock()
    private var heardAny = false
    private var levelFrames = 0
    private var loudest = 0f
    private val speaking = Thread({ speak() }, "talk-voice").apply { isDaemon = true }

    init {
        turns.hearsItself = true
        speaking.start()
    }

    /** Earbuds or headphones: the person can cut in while HQ talks. */
    fun earbuds(on: Boolean) = synchronized(lock) {
        earbuds = on
        turns.hearsItself = !on
    }

    /** Says nothing more. False when a line is still being made, so the voice must not be taken from under it. */
    fun close(): Boolean {
        synchronized(lock) { hush() }
        lines.clear()
        lines.add(Line.Stop)
        speaking.join(CLOSE_WAIT_MS)
        return !speaking.isAlive
    }

    fun command(command: TalkCommand) = synchronized(lock) {
        val mine = epoch.get()
        when (command) {
            is TalkCommand.Say -> if (maySay(command.reply)) {
                waiting?.let { if (it.turn == command.reply && it.part == 0L) it.part = clock() }
                lines.add(Line.Say(command.reply, command.text, command.aloud, mine))
            }
            is TalkCommand.Said -> if (reply == command.reply || waiting?.turn == command.reply) lines.add(Line.End(command.reply, mine))
            TalkCommand.Hush -> {
                hush()
                turns.hqIsDone()
                waitOutTheEcho()
            }
            is TalkCommand.Mute -> {
                muted = command.on
                turns.forget()
            }
            is TalkCommand.Patient -> turns.patient = command.on
            TalkCommand.End -> Unit
        }
    }

    /** Whether a part of [r] may be said: it is under way, it answers the turn that waits, or HQ brings it up while nobody speaks. */
    private fun maySay(r: Long): Boolean {
        if (reply == r) return true
        val own = r >= TalkWire.OWN_REPLIES_FROM
        val now = if (own) reply == null && turns.free && refused != r else waiting?.turn == r
        if (now) {
            reply = r
        } else if (own && refused != r) {
            refused = r
            tell(TalkEvent.NotNow(r))
        }
        return now
    }

    private fun hush(): String {
        epoch.incrementAndGet()
        reply = null
        sounding = false
        waiting = null
        return playing.clear()
    }

    private fun waitOutTheEcho() {
        deafUntil = if (earbuds) 0L else clock() + timing.echoMs
    }

    /** The next piece for the speaker, whose first sample is heard [aheadMs] from now. */
    fun fill(out: FloatArray, aheadMs: Long) = synchronized(lock) {
        playing.fill(out) { note ->
            when (note) {
                is TalkPlaying.Note.First -> if (reply == note.reply) began(note.reply, clock() + aheadMs + note.sampleAhead * 1000L / voice.rate)
                is TalkPlaying.Note.Done -> if (reply == note.reply || waiting?.turn == note.reply) {
                    // The last words are still on their way out of the speaker.
                    reply = null
                    sounding = false
                    waiting = null
                    turns.hqIsDone()
                    waitOutTheEcho()
                    if (deafUntil > 0) deafUntil += aheadMs
                    tell(TalkEvent.Spoken(note.reply))
                }
            }
        }
    }

    private fun began(r: Long, at: Long) {
        sounding = true
        turns.hqSounds()
        val waits = waiting?.takeIf { it.turn == r }?.let { w ->
            val part = if (w.part == 0L) at else w.part
            TalkWaits(w.known - w.ended, w.words - w.known, part - w.words, maxOf(0, at - part))
        }
        waiting = null
        tell(TalkEvent.Sounding(r, waits))
    }

    /** Takes sound from the microphone that ended just now. False when it can only be a microphone HQ may not use. */
    fun sound(sound: FloatArray): Boolean = synchronized(lock) {
        val ended = clock()
        if (!heardAny) heardAny = sound.any { it != 0f }
        if (!heardAny && ended - began > SILENT_FOR_MS) return false
        if (muted) {
            rest = FloatArray(0)
            return true
        }
        val all = rest + sound
        var at = 0
        while (all.size - at >= TalkTiming.FRAME) {
            val frame = all.copyOfRange(at, at + TalkTiming.FRAME)
            at += TalkTiming.FRAME
            val caught = ended - (all.size - at) * 1000L / TalkTiming.RATE
            if (caught < deafUntil) continue
            level(frame)
            frame(frame, caught)
        }
        rest = all.copyOfRange(at, all.size)
        true
    }

    private fun level(frame: FloatArray) {
        var sum = 0f
        for (x in frame) sum += x * x
        loudest = maxOf(loudest, sqrt(sum / frame.size))
        levelFrames += 1
        if (levelFrames < FRAMES_A_LEVEL) return
        // From a whisper (-55 dB) to a raised voice (-15 dB).
        val db = 20 * log10(maxOf(loudest, 1e-6f))
        levelFrames = 0
        loudest = 0f
        tell(TalkEvent.Level(((db + 55) / 40 * 100).toInt().coerceIn(0, 100)))
    }

    private fun frame(frame: FloatArray, caught: Long) {
        val known = clock()
        for (turned in turns.frame(frame, caught)) when (turned) {
            is Turned.Partial -> tell(TalkEvent.Partial(turned.text))
            is Turned.Heard -> {
                hush()
                waiting = Waiting(turned.turn, turned.endedMs, known, clock())
                tell(TalkEvent.Heard(turned.turn, turned.text))
            }
            is Turned.Resumed -> {
                hush()
                tell(TalkEvent.Resumed(turned.turn))
            }
            Turned.Hold -> playing.hold(true)
            Turned.Release -> playing.hold(false)
            Turned.CutIn -> reply?.let { r -> tell(TalkEvent.CutIn(r, hush())) }
        }
        // Somebody began to speak while HQ was about to bring something up: it waits.
        val r = reply
        if (r != null && r >= TalkWire.OWN_REPLIES_FROM && !sounding && !turns.free) {
            hush()
            refused = r
            tell(TalkEvent.NotNow(r))
        }
    }

    /** Makes the sound of each line in turn and puts it where the speaker takes it from. */
    private fun speak() {
        while (true) {
            when (val line = lines.take()) {
                Line.Stop -> return
                is Line.End -> synchronized(lock) { if (epoch.get() == line.epoch) playing.end(line.reply) }
                is Line.Say -> if (epoch.get() == line.epoch) {
                    val wanted = { epoch.get() == line.epoch }
                    var begun = false
                    try {
                        voice.say(line.aloud, wanted) { sound ->
                            // Checked again under the lock: it may have been hushed while it was made.
                            synchronized(lock) {
                                if (wanted() && sound.isNotEmpty()) {
                                    if (!begun) playing.add(line.reply, line.text)
                                    begun = true
                                    playing.more(sound)
                                }
                                wanted()
                            }
                        }
                    } catch (e: RuntimeException) {
                        if (wanted()) tell(TalkEvent.Failed(TalkTrouble.Voice, e.javaClass.simpleName))
                    }
                    synchronized(lock) { if (begun && wanted()) playing.whole() }
                }
            }
        }
    }

    private companion object {
        /** Frames between two levels: about ten a second. */
        const val FRAMES_A_LEVEL = 3
        /** A microphone that gives not one sound for this long is not allowed to listen. */
        const val SILENT_FOR_MS = 4_000L
        const val CLOSE_WAIT_MS = 5_000L
    }
}
