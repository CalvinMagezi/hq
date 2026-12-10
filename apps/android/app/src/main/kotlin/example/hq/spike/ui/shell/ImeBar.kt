package example.hq.spike.ui.shell

/**
 * How the bottom bar gives way to the keyboard. The bar does not vanish when the first sliver of keyboard shows and come back with a jump
 * when the last one leaves: it is squeezed by exactly as much as the keyboard covers, so the screen above it moves in one smooth line.
 */
object ImeBar {
    /** The room the bar still takes when the keyboard covers [imePx] of a bar [barPx] tall. */
    fun height(barPx: Int, imePx: Int): Int = (barPx - imePx).coerceAtLeast(0)

    /** True once the keyboard covers the whole bar, so the bar need not be drawn at all. */
    fun covers(barPx: Float, imePx: Int): Boolean = imePx >= barPx
}
