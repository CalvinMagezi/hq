package example.hq.spike.ui.theme

import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.Easing
import androidx.compose.animation.core.FastOutLinearInEasing
import androidx.compose.animation.core.FastOutSlowInEasing

/**
 * Every duration and curve the app moves with, in one place, so a screen never invents its own. The numbers are short on
 * purpose: the Galaxy A32 has a modest GPU, and a motion that is still running when the next tap lands feels slower than none.
 *
 * The system's animation scale needs no code here: Compose scales every `animate*` call by it, and at 0 ("Remove animations")
 * each one lands on its end value at once. That is also why nothing in the app uses a bare `delay` to wait for a motion.
 */
object Motion {
    /** A press, a fade-in of a line that has just appeared. */
    const val FAST_MS = 120

    /** A sheet rising or settling after a drag, a place fading in. */
    const val STANDARD_MS = 240

    /** The longest a sheet takes to travel its whole height. */
    const val SLOW_MS = 300

    /** Things arriving: quick at the start, soft at the end. */
    val Enter: Easing = FastOutSlowInEasing

    /** Things leaving: they pick up speed and are gone. */
    val Exit: Easing = FastOutLinearInEasing

    /** The press: a very short ease so the button answers within a frame or two. */
    val Press: Easing = CubicBezierEasing(0.2f, 0f, 0f, 1f)

    /** A pressed button shrinks to this much of its size, and dims to this alpha. */
    const val PRESSED_SCALE = 0.97f
    const val PRESSED_ALPHA = 0.85f

    /** How long a sheet takes to move from [from] to [to] (both 0..1 of its height): the full trip is [SLOW_MS], a short one never less than [FAST_MS]. */
    fun travelMs(from: Float, to: Float): Int =
        (SLOW_MS * kotlin.math.abs(to - from)).toInt().coerceIn(FAST_MS, SLOW_MS)
}

/**
 * The decisions behind pulling a sheet down, as plain numbers so they can be tested without a screen. A sheet is
 * [fraction] open: 1 is all the way up, 0 is gone off the bottom.
 */
object SheetDrag {
    /** A downward fling faster than this (dp per second) closes the sheet however little of it moved. */
    const val FLING_DP_PER_SECOND = 600f

    /** Past this much of the sheet still showing, a slow release springs back; under it, the sheet goes. */
    const val CLOSE_BELOW = 0.65f

    /** The fraction after the finger moves [dy] px down (negative is up) on a sheet [height] px tall; never past fully open or fully gone. */
    fun after(fraction: Float, dy: Float, height: Float): Float =
        if (height <= 0f) fraction else (fraction - dy / height).coerceIn(0f, 1f)

    /**
     * Whether letting go closes the sheet. [velocity] is px per second, positive when the finger is moving down; [flingPx] is the
     * fling threshold in px. A fast fling decides alone; a slow release closes only when most of the sheet has gone.
     */
    fun closes(fraction: Float, velocity: Float, flingPx: Float): Boolean = when {
        fraction >= 1f -> false
        velocity >= flingPx -> true
        velocity <= -flingPx -> false
        else -> fraction < CLOSE_BELOW
    }

    /** How much of an upward drag a sheet that is not fully open takes back before the list underneath scrolls (px of [dy], negative is up). */
    fun takesBack(fraction: Float, dy: Float, height: Float): Float {
        if (dy >= 0f || fraction >= 1f || height <= 0f) return 0f
        val room = (1f - fraction) * height
        return -minOf(-dy, room)
    }
}
