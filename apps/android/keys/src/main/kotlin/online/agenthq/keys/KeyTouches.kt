package online.agenthq.keys

/** Where a key sits. */
internal data class KeyPosition(val row: Int, val column: Int)

/**
 * Turns fingers on the keys into presses. A key types when its finger lifts, or as soon as the next key is
 * touched, so two thumbs that overlap type in the order they touched and no letter waits for a slow thumb.
 *
 * A finger types the key it came down on, even when it rolls off the edge on its way up. Only a finger that has
 * clearly gone somewhere else types nothing.
 *
 * Positions are parts of the whole: 0 to 1 across and down the keys.
 */
internal class KeyTouches(
    private val rows: () -> List<List<Key>>,
    private val on: Listener,
) {
    interface Listener {
        /** A finger landed on [at]. */
        fun landed(at: KeyPosition)
        fun lifted(at: KeyPosition)
        fun type(key: Key)
        fun backspaceHeld(held: Boolean)
    }

    private class Touch(val at: KeyPosition, val key: Key)

    private val fingers = HashMap<Long, Touch>()
    private var pending: Touch? = null
    private var deleting: Long? = null

    fun down(finger: Long, x: Float, y: Float) {
        // First, so that a page or capitals the last key brings are in place before this one is looked up.
        flush()
        val rows = rows()
        val at = keyAt(rows, x, y)
        val touch = Touch(at, rows[at.row][at.column])
        fingers[finger] = touch
        on.landed(at)
        if (touch.key.action == KeyAction.BACKSPACE) {
            on.type(touch.key)
            deleting = finger
            on.backspaceHeld(true)
        } else {
            pending = touch
        }
    }

    fun up(finger: Long, x: Float, y: Float) {
        val touch = fingers[finger] ?: return
        if (pending === touch && wentElsewhere(touch, x, y)) pending = null
        lift(finger, touch)
        if (pending === touch) flush()
    }

    /** The touch was taken away, so it types nothing. */
    fun cancel(finger: Long) {
        val touch = fingers[finger] ?: return
        if (pending === touch) pending = null
        lift(finger, touch)
    }

    private fun lift(finger: Long, touch: Touch) {
        fingers.remove(finger)
        if (deleting == finger) {
            deleting = null
            on.backspaceHeld(false)
        }
        on.lifted(touch.at)
    }

    private fun flush() {
        val touch = pending ?: return
        pending = null
        on.type(touch.key)
    }

    private fun wentElsewhere(touch: Touch, x: Float, y: Float): Boolean {
        val rows = rows()
        val row = rows.getOrNull(touch.at.row) ?: return false
        val left = row.take(touch.at.column).sumOf { it.weight.toDouble() }.toFloat() / row.width()
        val wide = touch.key.weight / row.width()
        val tall = 1f / rows.size
        val top = touch.at.row * tall
        // One key's width past the edge, by the size of a letter, so a slide off the space bar counts too.
        val reach = 1f / LETTERS_ACROSS
        return x < left - reach || x > left + wide + reach || y < top - tall || y > top + 2 * tall
    }

    private companion object {
        const val LETTERS_ACROSS = 10
    }
}

private fun List<Key>.width(): Float {
    var total = 0f
    for (key in this) total += key.weight
    return total
}

/** The key at [x], [y]. There are no gaps: a touch between two keys or at the very edge belongs to the nearest. */
internal fun keyAt(rows: List<List<Key>>, x: Float, y: Float): KeyPosition {
    val row = (y * rows.size).toInt().coerceIn(rows.indices)
    val keys = rows[row]
    var left = x * keys.width()
    for ((column, key) in keys.withIndex()) {
        left -= key.weight
        if (left < 0f) return KeyPosition(row, column)
    }
    return KeyPosition(row, keys.lastIndex)
}
