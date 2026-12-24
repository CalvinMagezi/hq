package example.hq.spike.ui.inbox

/**
 * Which read of the inbox may be shown. A read is several requests long, and one can start while another is still on its way (the
 * timer, a notice, an answer), so they can finish out of order. A read that began before the newest one shown, or before the owner's
 * last answer, is dropped: it still lists the card that was just answered. Used from the main thread only.
 */
internal class ReadOrder {
    private var started = 0
    private var oldest = 1

    /** A read starts; pass the number to [lands] when it is back. */
    fun begin(): Int = ++started

    /** Whether the read [turn] may be shown. When it may, every read that began before it no longer can. */
    fun lands(turn: Int): Boolean {
        if (turn < oldest) return false
        oldest = turn
        return true
    }

    /** The owner answered something: the reads on their way are out of date. */
    fun outdate() {
        oldest = started + 1
    }
}
