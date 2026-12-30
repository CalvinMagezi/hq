package example.hq.spike.talk

/** What is waiting to be heard (`apps/voice/src/playing.rs`). The speaker takes sound from here as it needs it. Not thread safe. */
class TalkPlaying {
    private class Part(val reply: Long, val text: String, val last: Boolean) {
        val sound = ArrayDeque<FloatArray>()
        /** How much of the first of [sound] has gone to the speaker. */
        var played = 0
        var begun = false
        /** More of it is on its way. */
        var open = !last
    }

    /** What the person hears: [sampleAhead] samples into the piece just filled. */
    sealed interface Note {
        data class First(val reply: Long, val sampleAhead: Int) : Note
        data class Done(val reply: Long) : Note
    }

    private val parts = ArrayDeque<Part>()
    private var now = -1L
    private val heard = ArrayList<String>()
    private var held = false

    /** Reply [reply] goes on with [text], whose sound comes with [more] until it is [whole]. */
    fun add(reply: Long, text: String) = parts.addLast(Part(reply, text, false))

    fun more(sound: FloatArray) = parts.last().sound.addLast(sound)

    fun whole() {
        parts.last().open = false
    }

    /** Reply [reply] has no more parts. */
    fun end(reply: Long) = parts.addLast(Part(reply, "", true))

    /** Stops at the next sample until released. What is waiting stays. */
    fun hold(on: Boolean) {
        held = on
    }

    /** Drops everything and gives what was heard of the reply under way. */
    fun clear(): String {
        parts.clear()
        held = false
        now = -1
        return heard.joinToString(" ").also { heard.clear() }
    }

    /** Fills [out], with quiet where there is nothing to say. */
    fun fill(out: FloatArray, note: (Note) -> Unit) {
        out.fill(0f)
        if (held) return
        var filled = 0
        while (true) {
            val part = parts.firstOrNull() ?: return
            if (part.last) {
                parts.removeFirst()
                now = -1
                heard.clear()
                note(Note.Done(part.reply))
                continue
            }
            val sound = part.sound.firstOrNull()
            if (sound == null) {
                // The speaker was faster than the voice: quiet until there is more of it.
                if (part.open) return
                parts.removeFirst()
                continue
            }
            if (filled == out.size) return
            if (!part.begun) {
                part.begun = true
                if (now != part.reply) {
                    now = part.reply
                    heard.clear()
                    note(Note.First(part.reply, filled))
                }
                heard += part.text
            }
            val n = minOf(sound.size - part.played, out.size - filled)
            sound.copyInto(out, filled, part.played, part.played + n)
            part.played += n
            filled += n
            if (part.played == sound.size) {
                part.sound.removeFirst()
                part.played = 0
            }
        }
    }
}
