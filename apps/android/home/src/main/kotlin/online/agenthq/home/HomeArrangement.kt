package online.agenthq.home

import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.pager.PagerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import kotlinx.coroutines.delay

private const val EDGE_HOLD_MS = 600L

internal data class HomeTarget(
    val cell: HomeCell? = null,
    val drawerId: String? = null,
    val emptyPage: Int? = null,
)

internal data class HomePress(val target: HomeTarget, val app: LaunchableApp, val position: Offset)

internal data class WidgetPress(
    val widget: HomeWidgetPlacement,
    val position: Offset,
    val anchorOffset: Offset,
    val bounds: Rect,
)

internal class HomeArrangement {
    var editing by mutableStateOf(false)
    var menu by mutableStateOf<HomePress?>(null)
    var holdingIcon by mutableStateOf(false)
        private set
    var dragged by mutableStateOf<HomePress?>(null)
        private set
    var draggedWidget by mutableStateOf<WidgetPress?>(null)
        private set
    private var pressedWidget: WidgetPress? = null
    var position by mutableStateOf(Offset.Zero)
        private set
    var root: LayoutCoordinates? = null
    private var pressed: HomePress? = null
    private val targets = mutableMapOf<HomeTarget, LayoutCoordinates>()

    fun register(target: HomeTarget, coordinates: LayoutCoordinates) {
        targets[target] = coordinates
    }

    fun unregister(target: HomeTarget) {
        targets.remove(target)
    }

    fun size(target: HomeTarget): IntSize? = targets[target]?.takeIf { it.isAttached }?.size

    fun bounds(target: HomeTarget): Rect? {
        val frame = root?.takeIf { it.isAttached } ?: return null
        val cell = targets[target]?.takeIf { it.isAttached } ?: return null
        return frame.localBoundingBoxOf(cell)
    }

    fun hit(position: Offset, page: Int, drawer: Boolean): HomeTarget? =
        targets.keys.firstOrNull { target ->
            val visible = when (val cell = target.cell) {
                is HomeCell.Grid -> !drawer && cell.page == page
                is HomeCell.Dock -> !drawer
                null -> drawer && target.drawerId != null
            }
            visible && bounds(target)?.contains(position) == true
        }

    fun begin(at: Offset, target: HomeTarget?, app: LaunchableApp?) {
        pressed = if (target == null || app == null) null else HomePress(target, app, at)
        holdingIcon = pressed != null
        if (app == null && (target?.cell is HomeCell.Grid || target?.emptyPage != null)) editing = true
    }

    fun beginWidget(at: Offset, widget: HomeWidgetPlacement) {
        val cells = widget.coveredCells()
        val anchor = bounds(HomeTarget(cell = cells.first())) ?: return
        val end = bounds(HomeTarget(cell = cells.last())) ?: return
        val footprint = Rect(minOf(anchor.left, end.left), anchor.top, maxOf(anchor.right, end.right), end.bottom)
        pressedWidget = WidgetPress(widget, at, anchor.center - at, footprint)
        holdingIcon = true
    }

    fun move(at: Offset, closeDrawer: () -> Unit) {
        position = at
        draggedWidget = pressedWidget
        val source = pressed ?: return
        if (dragged == null && source.target.drawerId != null) closeDrawer()
        dragged = source
    }

    fun end(drop: (HomePress, Offset) -> Unit, dropWidget: (WidgetPress, Offset) -> Unit) {
        val lifted = dragged
        if (lifted != null) drop(lifted, position)
        else if (pressed?.target?.cell != null) menu = pressed
        draggedWidget?.let { dropWidget(it, position + it.anchorOffset) }
        cancel()
    }

    fun cancel() {
        holdingIcon = false
        pressed = null
        dragged = null
        pressedWidget = null
        draggedWidget = null
    }
}

@Composable
internal fun Modifier.homeGestures(
    arrangement: HomeArrangement,
    begin: (Offset) -> Unit,
    closeDrawer: () -> Unit,
    drop: (HomePress, Offset) -> Unit,
    dropWidget: (WidgetPress, Offset) -> Unit,
): Modifier {
    val onBegin by rememberUpdatedState(begin)
    val onClose by rememberUpdatedState(closeDrawer)
    val onDrop by rememberUpdatedState(drop)
    val onDropWidget by rememberUpdatedState(dropWidget)
    return onGloballyPositioned { arrangement.root = it }.pointerInput(arrangement) {
        detectDragGesturesAfterLongPress(
            onDragStart = { onBegin(it) },
            onDrag = { change, _ -> arrangement.move(change.position, onClose) },
            onDragEnd = { arrangement.end(onDrop, onDropWidget) },
            onDragCancel = arrangement::cancel,
        )
    }
}

@Composable
internal fun Modifier.homeTarget(arrangement: HomeArrangement, target: HomeTarget): Modifier {
    DisposableEffect(arrangement, target) {
        onDispose { arrangement.unregister(target) }
    }
    return onGloballyPositioned { arrangement.register(target, it) }
}

@Composable
internal fun FlipPageAtEdge(arrangement: HomeArrangement, pager: PagerState, pageCount: Int) {
    val edge = with(LocalDensity.current) { Tokens.SwipeDistance.toPx() }
    val direction = if (LocalLayoutDirection.current == LayoutDirection.Ltr) 1 else -1
    val width = arrangement.root?.size?.width ?: 0
    val step = when {
        (arrangement.dragged == null && arrangement.draggedWidget == null) || width == 0 -> 0
        arrangement.position.x < edge -> -direction
        arrangement.position.x > width - edge -> direction
        else -> 0
    }
    LaunchedEffect(step, pager, pageCount) {
        if (step == 0) return@LaunchedEffect
        while (true) {
            val next = pager.currentPage + step
            if (next !in 0 until pageCount) break
            delay(EDGE_HOLD_MS)
            pager.scrollToPage(next)
        }
    }
}
