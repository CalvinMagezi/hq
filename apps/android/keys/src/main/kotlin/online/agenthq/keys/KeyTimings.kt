package online.agenthq.keys

/**
 * How long the keyboard took to act on each of the last key presses, so its speed can be read on the phone
 * that matters. Only durations are kept, never what was typed, and only in memory.
 */
internal object KeyTimings {
    private val recent = LongArray(500)
    private var next = 0
    private var held = 0

    @Synchronized
    fun add(micros: Long) {
        recent[next] = micros
        next = (next + 1) % recent.size
        if (held < recent.size) held++
    }

    /** Null until there has been a press. */
    @Synchronized
    fun summary(): Summary? {
        if (held == 0) return null
        val sorted = recent.copyOf(held).also { it.sort() }
        return Summary(held, sorted[(held - 1) / 2], sorted[(held - 1) * 95 / 100])
    }

    @Synchronized
    fun clear() {
        next = 0
        held = 0
    }

    data class Summary(val count: Int, val medianMicros: Long, val slowMicros: Long)
}
