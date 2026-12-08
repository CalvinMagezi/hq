package example.hq.spike.ui.shell

import android.os.Build
import android.provider.Settings
import android.view.HapticFeedbackConstants
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import example.hq.spike.ui.theme.Motion

/** The two kinds of tick the app makes: a light one, and a firmer one for a button that does something (approve, undo, allow). */
enum class Haptic { Tick, Confirm }

object Haptics {
    /** HapticFeedbackConstants.CONFIRM, which only Android 11 and later have. Written as a number so Android 8 to 10 never touch it. */
    private const val CONFIRM = 16

    /** A tick is made only while the person has touch feedback on and has not turned animations off ("Remove animations" also means no extras). */
    fun enabled(touchFeedback: Boolean, animatorDurationScale: Float): Boolean = touchFeedback && animatorDurationScale > 0f

    /** The platform constant for [kind] on [sdk]; before Android 11 a Confirm is the same light tick. */
    fun constant(kind: Haptic, sdk: Int): Int = when (kind) {
        Haptic.Tick -> HapticFeedbackConstants.CLOCK_TICK
        Haptic.Confirm -> if (sdk >= Build.VERSION_CODES.R) CONFIRM else HapticFeedbackConstants.CLOCK_TICK
    }
}

/** Makes a tick of the given kind, unless the phone's settings say no. */
@Composable
fun rememberHaptic(): (Haptic) -> Unit {
    val view = LocalView.current
    val context = LocalContext.current
    return remember(view, context) {
        { kind ->
            val resolver = context.contentResolver
            val touchOn = Settings.System.getInt(resolver, Settings.System.HAPTIC_FEEDBACK_ENABLED, 1) != 0
            val animScale = Settings.Global.getFloat(resolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f)
            if (Haptics.enabled(touchOn, animScale)) view.performHapticFeedback(Haptics.constant(kind, Build.VERSION.SDK_INT))
        }
    }
}

/**
 * A button's finger state: whether it is held down, and the tick to make when it is tapped. Every filled or outlined button of
 * the app uses one so a press shows at once (it shrinks a little and dims) on any background, where the platform ripple is close
 * to invisible on the green and red fills.
 *
 * ```
 * val press = rememberPress()
 * Box(Modifier.pressFrame(press, enabled).clip(shape).background(color).pressClick(press, enabled, Haptic.Confirm, onClick = onClick))
 * ```
 * [pressFrame] goes first, so the fill moves with the label; [pressClick] replaces `clickable`.
 */
@Stable
class Press internal constructor(internal val source: MutableInteractionSource, private val pressed: State<Boolean>, private val haptic: (Haptic) -> Unit) {
    val isPressed: Boolean get() = pressed.value
    internal fun fire(kind: Haptic?) { if (kind != null) haptic(kind) }
}

@Composable
fun rememberPress(): Press {
    val source = remember { MutableInteractionSource() }
    val pressed = source.collectIsPressedAsState()
    val haptic = rememberHaptic()
    return remember(source, haptic) { Press(source, pressed, haptic) }
}

/** The pressed look: a little smaller and dimmer while the finger is down, back over [Motion.FAST_MS] when it lifts. */
@Composable
fun Modifier.pressFrame(press: Press, enabled: Boolean = true): Modifier {
    val down by animateFloatAsState(if (press.isPressed && enabled) 1f else 0f, tween(Motion.FAST_MS, easing = Motion.Press), label = "press")
    return this.graphicsLayer {
        val scale = 1f - (1f - Motion.PRESSED_SCALE) * down
        scaleX = scale
        scaleY = scale
        alpha = 1f - (1f - Motion.PRESSED_ALPHA) * down
    }
}

/** `clickable` that feeds [press] and makes [haptic] (when given) before it runs [onClick]. */
@Composable
fun Modifier.pressClick(press: Press, enabled: Boolean = true, haptic: Haptic? = null, role: Role? = Role.Button, onClickLabel: String? = null, onClick: () -> Unit): Modifier =
    this.clickable(
        interactionSource = press.source, indication = LocalIndication.current, enabled = enabled, onClickLabel = onClickLabel, role = role,
        onClick = { press.fire(haptic); onClick() },
    )
