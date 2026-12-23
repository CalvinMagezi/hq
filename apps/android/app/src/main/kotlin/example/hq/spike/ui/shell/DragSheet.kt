package example.hq.spike.ui.shell

import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.core.FastOutLinearInEasing
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.Velocity
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * The numbers behind every sheet's drag, in plain functions so a JVM test can pin them. Distances are pixels down from the
 * sheet's resting place; velocity is pixels a second, positive when the finger moves down.
 */
object SheetMotion {
    /** A flick at least this fast down puts the sheet away however short the drag; the same flick up always keeps it. */
    const val FLING_PX_PER_S = 1200f

    /** Without a flick, past this share of the sheet's own height the sheet goes. */
    const val DISTANCE_FRACTION = 0.35f

    /** How far the sheet follows the system's back gesture at its fullest, as a share of its height. */
    const val BACK_TRAVEL = 0.25f

    const val ENTER_MS = 240
    const val EXIT_MS = 180

    /** True when letting go at [offset] with [velocity] puts the sheet away; false means it springs back. */
    fun shouldDismiss(offset: Float, velocity: Float, height: Float): Boolean {
        if (height <= 0f || offset <= 0f) return false
        if (velocity >= FLING_PX_PER_S) return true
        if (velocity <= -FLING_PX_PER_S) return false
        return offset >= height * DISTANCE_FRACTION
    }

    /** The sheet never goes above its resting place and never further down than its own height. */
    fun clamp(offset: Float, height: Float): Float = offset.coerceIn(0f, if (height > 0f) height else 0f)

    /** The dim behind the sheet, 0 to 1 of its full strength: fully there at rest, gone when the sheet is. Nothing before the sheet is measured. */
    fun scrimShare(offset: Float, height: Float): Float = if (height <= 0f) 0f else (1f - offset / height).coerceIn(0f, 1f)

    /** Below this height the phone is held sideways, and a sheet takes nearly all of it. */
    const val SHORT_SCREEN_DP = 480

    /** The space left above a tall sheet: [wantedDp], or just a strip to tap when the screen is short, so the sheet has room for what it shows. */
    fun topDp(wantedDp: Float, screenHeightDp: Int): Float = if (screenHeightDp < SHORT_SCREEN_DP) minOf(wantedDp, SHORT_TOP_DP) else wantedDp

    private const val SHORT_TOP_DP = 24f

    /** Where the sheet sits while the system's back gesture is [progress] (0 to 1) of the way across. */
    fun backOffset(progress: Float, height: Float): Float = progress.coerceIn(0f, 1f) * height * BACK_TRAVEL
}

/** [SheetMotion.topDp] for the screen as it is held now. */
@Composable
fun sheetTop(wanted: Dp): Dp = SheetMotion.topDp(wanted.value, LocalConfiguration.current.screenHeightDp).dp

/**
 * One sheet's position while a finger moves it or it moves by itself. A sheet that uses it comes up from the foot of the
 * screen, follows the finger down, settles by the finger's speed, puts the scrim away with it, and follows the back gesture.
 * The sheet is drawn at [offset] with a graphics layer, so none of it re-lays-out the sheet's content.
 */
@Stable
class SheetDragState internal constructor(private val scope: CoroutineScope, private val onClosed: State<() -> Unit>) {
    /** Pixels the sheet sits below its resting place. Read it only inside a graphics layer or a draw. */
    var offset by mutableFloatStateOf(0f)
        private set

    /** The sheet's own height, 0 until it is measured. */
    var height by mutableFloatStateOf(0f)
        private set

    private var job: Job? = null
    private var entered = false
    private var closing = false

    internal fun measured(h: Float) {
        height = h
        if (!entered && h > 0f) {
            entered = true
            offset = h
            job = scope.launch { run(0f, 0f, tween(SheetMotion.ENTER_MS, easing = FastOutSlowInEasing)) }
        }
    }

    internal fun grab() {
        if (closing) return
        job?.cancel()
    }

    internal fun dragBy(delta: Float) {
        if (closing) return
        job?.cancel()
        offset = SheetMotion.clamp(offset + delta, height)
    }

    /** The finger let go: away if it is far or fast enough, otherwise back to rest with the finger's speed carried on. */
    internal fun release(velocity: Float) {
        if (closing) return
        job?.cancel()
        if (SheetMotion.shouldDismiss(offset, velocity, height)) dismiss(velocity)
        else job = scope.launch { run(0f, velocity, spring(dampingRatio = Spring.DampingRatioNoBouncy, stiffness = Spring.StiffnessMediumLow)) }
    }

    /** Slide the sheet away, then tell its owner. Back, the scrim, a Close button and a drag all end here. */
    fun dismiss(velocity: Float = 0f) {
        if (closing) return
        closing = true
        job?.cancel()
        job = scope.launch {
            run(height, velocity.coerceAtLeast(0f), tween(SheetMotion.EXIT_MS, easing = FastOutLinearInEasing))
            onClosed.value()
            // The owner may refuse to close (a request still running): if the sheet is still here a moment later, bring it back.
            delay(KEEP_CHECK_MS)
            closing = false
            run(0f, 0f, tween(SheetMotion.ENTER_MS, easing = FastOutSlowInEasing))
        }
    }

    internal fun followBack(progress: Float) {
        if (closing) return
        job?.cancel()
        offset = SheetMotion.backOffset(progress, height)
    }

    internal fun cancelBack() {
        if (closing) return
        job?.cancel()
        job = scope.launch { run(0f, 0f, tween(SheetMotion.EXIT_MS, easing = FastOutSlowInEasing)) }
    }

    private suspend fun run(target: Float, velocity: Float, spec: androidx.compose.animation.core.AnimationSpec<Float>) {
        animate(offset, target, velocity, spec) { value, _ -> offset = value }
    }

    /**
     * Lets a list inside the sheet hand its pull to the sheet: a pull down that the list cannot use (it is at its top) moves
     * the sheet, a pull up gives the sheet back first, and a fling that starts with the sheet pulled down is the sheet's own.
     */
    internal fun connection(): NestedScrollConnection = object : NestedScrollConnection {
        override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset {
            val dy = available.y
            if (source != NestedScrollSource.UserInput || dy >= 0f || offset <= 0f) return Offset.Zero
            val used = maxOf(dy, -offset)
            dragBy(used)
            return Offset(0f, used)
        }

        override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset {
            val dy = available.y
            if (source != NestedScrollSource.UserInput || dy <= 0f) return Offset.Zero
            dragBy(dy)
            return Offset(0f, dy)
        }

        override suspend fun onPreFling(available: Velocity): Velocity {
            if (offset <= 0f) return Velocity.Zero
            release(available.y)
            return available
        }
    }

    private companion object {
        const val KEEP_CHECK_MS = 150L
    }
}

/** The drag state of one sheet. [onClosed] runs once the sheet has slid away; it is the sheet's old close callback. */
@Composable
fun rememberSheetDrag(onClosed: () -> Unit): SheetDragState {
    val scope = rememberCoroutineScope()
    val latest = rememberUpdatedState(onClosed)
    return remember(scope) { SheetDragState(scope, latest) }
}

/**
 * Put on the sheet's own box, before its clip and background: it slides in from the foot, follows a vertical drag anywhere on it
 * that nothing inside takes (and a pull the lists inside pass on), and slides away. Taps and horizontal gestures are left alone.
 */
@Composable
fun Modifier.sheetDrag(state: SheetDragState, enabled: Boolean = true): Modifier {
    val connection = remember(state) { state.connection() }
    val draggable = rememberDraggableState { state.dragBy(it) }
    // The gestures sit outside the layer on purpose: a gesture node that moves with the finger reads its own movement back as part
    // of the finger's, and the sheet follows only half as far (the Robolectric test showed it). The sheet's rows are inside the layer
    // and are hit-tested through its transform, and a moved sheet always stays within the place it rests in, so nothing is lost.
    return this
        .onSizeChanged { state.measured(it.height.toFloat()) }
        .then(if (enabled) Modifier.nestedScroll(connection) else Modifier)
        .draggable(
            state = draggable, orientation = Orientation.Vertical, enabled = enabled,
            onDragStarted = { state.grab() },
            onDragStopped = { velocity -> state.release(velocity) },
        )
        .graphicsLayer {
            translationY = state.offset
            // Hidden for the one frame before the sheet is measured, so it never shows at rest and then jumps down to come up.
            alpha = if (state.height > 0f) 1f else 0f
        }
}

/** The dim behind a sheet: it fades with the sheet's travel, and a tap on it slides the sheet away unless [enabled] is false (the sheet is busy) or [onTap] says otherwise. */
@Composable
fun SheetScrim(state: SheetDragState, strength: Float = 0.62f, label: String? = null, enabled: Boolean = true, onTap: (() -> Unit)? = null) {
    Box(
        Modifier.fillMaxSize()
            .graphicsLayer { alpha = SheetMotion.scrimShare(state.offset, state.height) }
            .background(Color.Black.copy(alpha = strength))
            .clickable(enabled = enabled, interactionSource = remember { MutableInteractionSource() }, indication = null, onClickLabel = label, onClick = { if (onTap != null) onTap() else state.dismiss() }),
    )
}

/** The system back gesture (button or swipe) moves the sheet with the finger on Android 13 and up, and slides it away on release. */
@Composable
fun SheetBackHandler(state: SheetDragState, enabled: Boolean = true) {
    PredictiveBackHandler(enabled = enabled) { progress ->
        try {
            progress.collect { state.followBack(it.progress) }
            state.dismiss()
        } catch (e: CancellationException) {
            state.cancelBack()
        }
    }
}
