@file:OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)

package online.agenthq.home

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.spring
import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitLongPressOrCancellation
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.changedToUpIgnoreConsumed
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import kotlin.math.abs

/** Opens the app menu from a long press. Only the Minimal home provides one. */
internal fun interface AppMenuOpener {
    fun open(app: LaunchableApp, anchor: LayoutCoordinates)
}

internal val LocalAppMenu = compositionLocalOf<AppMenuOpener?> { null }

/** Tap opens the app. Where a menu is provided, a long press opens it too. */
@Composable
internal fun Modifier.appActions(app: LaunchableApp, click: () -> Unit): Modifier {
    val opener = LocalAppMenu.current ?: return clickable(role = Role.Button, onClick = click)
    val menuLabel = stringResource(R.string.open_app_menu)
    var anchor by remember { mutableStateOf<LayoutCoordinates?>(null) }
    return onGloballyPositioned { anchor = it }.combinedClickable(
        role = Role.Button,
        onLongClickLabel = menuLabel,
        onLongClick = { anchor?.let { opener.open(app, it) } },
        onClick = click,
    )
}

/**
 * The bottom strip of the Minimal home. HQ stays fixed at the left, and only the favourites to its
 * right scroll. Holding a favourite lifts it: drag to move it, or let go for its menu.
 */
@Composable
internal fun MinimalDock(
    hqApp: LaunchableApp?,
    favourites: List<LaunchableApp>,
    reduceMotion: Boolean,
    launch: (LaunchableApp) -> Unit,
    move: (id: String, target: String) -> Unit,
) {
    Row(Modifier.fillMaxWidth().testTag("home-dock"), verticalAlignment = Alignment.CenterVertically) {
        if (hqApp != null) {
            DockIcon(hqApp, Modifier.testTag("home-dock-hq").clip(DockShape).clickable(role = Role.Button) { launch(hqApp) })
            Spacer(Modifier.width(Tokens.Gap))
        }
        FavouriteRow(favourites, reduceMotion, launch, move, Modifier.weight(1f))
    }
}

private val DockShape = RoundedCornerShape(Tokens.SmallRadius)

/** The icon being held. [finger] is where it is on screen, measured from the start of the row. */
private data class DockDrag(val from: Int, val grabbedAt: Float, val finger: Float, val moved: Boolean)

private const val LIFTED_SCALE = 1.15f
private const val EDGE_SCROLL_DP = 6

@Composable
private fun FavouriteRow(
    favourites: List<LaunchableApp>,
    reduceMotion: Boolean,
    launch: (LaunchableApp) -> Unit,
    move: (id: String, target: String) -> Unit,
    modifier: Modifier,
) {
    val scroll = rememberScrollState()
    val opener = LocalAppMenu.current
    val haptics = LocalHapticFeedback.current
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val density = LocalDensity.current
    val slot = with(density) { (Tokens.TouchTarget + Tokens.Gap).toPx() }
    val icon = with(density) { Tokens.TouchTarget.toPx() }
    val edgeStep = with(density) { EDGE_SCROLL_DP.dp.toPx() }
    var width by remember { mutableStateOf(0) }
    var drag by remember { mutableStateOf<DockDrag?>(null) }
    val anchors = remember { HashMap<String, LayoutCoordinates>() }
    val apps by rememberUpdatedState(favourites)
    val openMenu by rememberUpdatedState(opener)
    val onMove by rememberUpdatedState(move)
    val dragged = drag
    // Scrolling under a still finger moves the icon too, so the offset includes the scroll position.
    val offset = if (dragged == null) 0f else dragged.finger + scroll.value - dragged.grabbedAt
    val target = if (dragged == null) 0 else dockTarget(dragged.from, offset, slot, favourites.size)
    val sign = if (rtl) -1f else 1f
    val moving = dragged?.moved == true

    LaunchedEffect(moving) {
        if (!moving) return@LaunchedEffect
        while (true) {
            withFrameNanos { }
            val finger = drag?.finger ?: break
            if (finger < icon / 2) scroll.scrollBy(-edgeStep) else if (finger > width - icon / 2) scroll.scrollBy(edgeStep)
        }
    }

    Row(
        modifier.onSizeChanged { width = it.width }.horizontalScroll(scroll).testTag("home-favourites")
            .pointerInput(rtl) {
                fun fromStart(x: Float) = if (rtl) size.width - x else x
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false)
                    val from = dockSlotAt(fromStart(down.position.x), slot, icon, apps.size) ?: return@awaitEachGesture
                    val held = awaitLongPressOrCancellation(down.id) ?: return@awaitEachGesture
                    val id = apps.getOrNull(from)?.id ?: return@awaitEachGesture
                    val at = fromStart(held.position.x)
                    haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                    drag = DockDrag(from, at, at - scroll.value, moved = false)
                    try {
                        while (true) {
                            // The first pass, so the icon's own tap and the row's scroll both stand down.
                            val event = awaitPointerEvent(PointerEventPass.Initial)
                            val change = event.changes.firstOrNull { it.id == down.id } ?: break
                            event.changes.forEach { it.consume() }
                            val current = drag ?: break
                            if (change.changedToUpIgnoreConsumed()) {
                                val now = apps
                                if (now.getOrNull(from)?.id != id) break
                                if (current.moved) {
                                    val dx = current.finger + scroll.value - current.grabbedAt
                                    val to = dockTarget(from, dx, slot, now.size)
                                    if (to != from) onMove(id, now[to].id)
                                } else {
                                    anchors[id]?.takeIf { it.isAttached }?.let { openMenu?.open(now[from], it) }
                                }
                                break
                            }
                            val finger = fromStart(change.position.x) - scroll.value
                            val travelled = abs(finger + scroll.value - current.grabbedAt) > viewConfiguration.touchSlop
                            drag = current.copy(finger = finger, moved = current.moved || travelled)
                        }
                    } finally {
                        drag = null
                    }
                }
            },
        horizontalArrangement = Arrangement.spacedBy(Tokens.Gap),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val menuLabel = stringResource(R.string.open_app_menu)
        val earlier = stringResource(R.string.move_favourite_earlier)
        val later = stringResource(R.string.move_favourite_later)
        favourites.forEachIndexed { index, app ->
            key(app.id) {
                val lifted = dragged?.from == index
                val aside = if (dragged == null || lifted) 0f else dockShift(index, dragged.from, target) * slot
                // Snaps once the finger is up: the new order is already in place by then.
                val settled by animateFloatAsState(aside, if (dragged == null || reduceMotion) snap() else spring(), label = "dock")
                DockIcon(
                    app,
                    Modifier.zIndex(if (lifted) 1f else 0f)
                        .graphicsLayer {
                            translationX = sign * if (lifted) offset else settled
                            val scale = if (lifted) LIFTED_SCALE else 1f
                            scaleX = scale
                            scaleY = scale
                        }
                        .onGloballyPositioned { anchors[app.id] = it }
                        // Before the click, so the mark under a finger has the icon's corners.
                        .clip(DockShape)
                        .clickable(role = Role.Button) { launch(app) }
                        .semantics {
                            if (opener != null) {
                                onLongClick(menuLabel) {
                                    anchors[app.id]?.let { opener.open(app, it) }
                                    true
                                }
                            }
                            customActions = buildList {
                                favourites.getOrNull(index - 1)?.let { before ->
                                    add(CustomAccessibilityAction(earlier) { move(app.id, before.id); true })
                                }
                                favourites.getOrNull(index + 1)?.let { after ->
                                    add(CustomAccessibilityAction(later) { move(app.id, after.id); true })
                                }
                            }
                        },
                )
            }
        }
    }
}

@Composable
private fun DockIcon(app: LaunchableApp, modifier: Modifier) {
    val bitmap = rememberAppIcon(app)
    Box(
        modifier.size(Tokens.TouchTarget).clip(DockShape),
        contentAlignment = Alignment.Center,
    ) {
        if (bitmap != null) {
            Image(bitmap, app.label, Modifier.size(Tokens.DockIcon).notifiedDot(app.packageName))
        } else {
            BasicText(
                app.label,
                style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = 10.sp, textAlign = TextAlign.Center),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}
