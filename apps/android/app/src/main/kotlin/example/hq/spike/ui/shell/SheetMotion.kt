package example.hq.spike.ui.shell

import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Velocity
import example.hq.spike.ui.theme.Motion
import example.hq.spike.ui.theme.SheetDrag
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/**
 * What a bottom sheet needs to move like one: it rises when it opens, follows a finger pulled down on its handle (or on its list
 * when the list is already at the top), and either goes or springs back when the finger lifts. [fraction] is how much of the sheet
 * shows, 1 all the way up and 0 gone below the screen. It is read only while drawing (see [sheetLayer] and [scrimLayer]), so a
 * drag moves the sheet without recomposing anything.
 *
 * The sheet's owner decides what "close" means: a `dismissRequest` runs when a pull or a tap asks for it.
 */
class SheetMotion(private val scope: CoroutineScope, private val flingPx: Float, startOpen: Boolean = false) {
    var fraction by mutableFloatStateOf(if (startOpen) 1f else 0f)
        private set
    private var height = 0f
    private var job: Job? = null

    internal fun measured(heightPx: Float) { height = heightPx }

    /** Moves the sheet to [target] (0 or 1) over a time that fits the distance, then runs [then]. A new motion or a new drag replaces a running one, and [then] is skipped. */
    fun animateTo(target: Float, then: () -> Unit = {}) {
        job?.cancel()
        val from = fraction
        job = scope.launch {
            animate(from, target, animationSpec = tween(Motion.travelMs(from, target), easing = if (target >= from) Motion.Enter else Motion.Exit)) { value, _ -> fraction = value }
            then()
        }
    }

    fun open() = animateTo(1f)

    /** A finger has taken hold: whatever was moving stops where it is. */
    fun grab() { job?.cancel(); job = null }

    /** Follows the finger by [dy] px (positive is down, negative up) and returns how much of it the sheet used, with the same sign. */
    fun dragBy(dy: Float): Float {
        val before = fraction
        fraction = SheetDrag.after(before, dy, height)
        return (before - fraction) * height
    }

    /** The finger lifted at [velocity] px per second (positive is down): ask to close, or go back up. */
    fun release(velocity: Float, dismissRequest: () -> Unit) {
        if (fraction >= 1f) return
        if (SheetDrag.closes(fraction, velocity, flingPx)) dismissRequest() else open()
    }

    /** Lets a list inside the sheet hand its leftover pull to the sheet: pulling down at the list's top drags the sheet, pushing up first takes it back. */
    fun connection(dismissRequest: () -> Unit): NestedScrollConnection = object : NestedScrollConnection {
        override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset {
            if (source != NestedScrollSource.UserInput) return Offset.Zero
            val back = SheetDrag.takesBack(fraction, available.y, height)
            if (back == 0f) return Offset.Zero
            grab()
            return Offset(0f, dragBy(back))
        }

        override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset {
            if (source != NestedScrollSource.UserInput || available.y <= 0f) return Offset.Zero
            grab()
            return Offset(0f, dragBy(available.y))
        }

        override suspend fun onPreFling(available: Velocity): Velocity {
            if (fraction >= 1f) return Velocity.Zero
            release(available.y, dismissRequest)
            return available
        }
    }
}

/** A [SheetMotion] that lives as long as the sheet on screen. */
@Composable
fun rememberSheetMotion(startOpen: Boolean = false): SheetMotion {
    val scope = rememberCoroutineScope()
    val fling = SheetDrag.FLING_DP_PER_SECOND * LocalDensity.current.density
    return remember { SheetMotion(scope, fling, startOpen) }
}

/**
 * The sheet's body: it slides by [SheetMotion.fraction] of its own height (a GPU layer, so a drag costs no layout) and tells the
 * motion how tall it is. Put it on the sheet itself, before its shape and background, so the whole sheet moves.
 */
fun Modifier.sheetLayer(motion: SheetMotion): Modifier =
    this.onSizeChanged { motion.measured(it.height.toFloat()) }.graphicsLayer { translationY = (1f - motion.fraction) * size.height }

/** The dimmed screen behind a sheet fades with how far up the sheet is. Put it before the scrim's background. */
fun Modifier.scrimLayer(motion: SheetMotion): Modifier = this.graphicsLayer { alpha = motion.fraction }

/** The handle strip: a finger pulled down on it moves the sheet. */
@Composable
fun Modifier.sheetHandle(motion: SheetMotion, dismissRequest: () -> Unit): Modifier {
    val latest by rememberUpdatedState(dismissRequest)
    val state = rememberDraggableState { dy -> motion.dragBy(dy) }
    return this.draggable(
        state, Orientation.Vertical,
        onDragStarted = { motion.grab() },
        onDragStopped = { velocity -> motion.release(velocity) { latest() } },
    )
}

/** A list or column inside the sheet that should hand its leftover pull down to the sheet. */
@Composable
fun Modifier.sheetScroll(motion: SheetMotion, dismissRequest: () -> Unit): Modifier {
    val latest by rememberUpdatedState(dismissRequest)
    val connection = remember(motion) { motion.connection { latest() } }
    return this.nestedScroll(connection)
}
