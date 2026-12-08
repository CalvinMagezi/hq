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

    /** A sheet rising or settling, a place fading in. */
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
}
