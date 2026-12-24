package online.agenthq.home

import android.appwidget.AppWidgetHostView
import android.os.Build
import android.os.Bundle
import android.util.SizeF
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.absoluteOffset
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.viewinterop.AndroidView
import kotlin.math.roundToInt

@Composable
internal fun HomeWidgetTile(
    widget: HomeWidgetPlacement,
    host: HomeWidgetHost,
    arrangement: HomeArrangement,
    modifier: Modifier,
    width: Dp,
    height: Dp,
    editing: Boolean,
) {
    val info = remember(host, widget.appWidgetId, widget.provider) { host.info(widget) } ?: return
    Box(modifier.size(width, height).clipToBounds()) {
        if (arrangement.draggedWidget?.widget == widget) return@Box
        // An app can draw its widget differently for a phone on its side, and picks when the view is made.
        val orientation = LocalConfiguration.current.orientation
        key(orientation) {
            AndroidView(
                factory = { host.createView(widget, info) },
                modifier = Modifier.fillMaxSize(),
                update = { view ->
                    view.importantForAccessibility = if (editing) {
                        View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
                    } else {
                        View.IMPORTANT_FOR_ACCESSIBILITY_AUTO
                    }
                    view.reportSize(width, height)
                },
            )
        }
        if (editing) {
            // Keep RemoteViews taps out of the edit gesture path.
            Box(Modifier.fillMaxSize().pointerInput(Unit) {
                awaitPointerEventScope { while (true) awaitPointerEvent() }
            })
            val label = stringResource(R.string.remove_widget)
            val shape = RoundedCornerShape(Tokens.SmallRadius)
            HomeButton(
                stringResource(R.string.remove_widget_symbol),
                { host.remove(widget) },
                Modifier.align(Alignment.TopEnd).background(Tokens.Panel, shape)
                    .semantics { contentDescription = label },
            )
        }
    }
}

@Suppress("DEPRECATION")
private fun AppWidgetHostView.reportSize(width: Dp, height: Dp) {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
        updateAppWidgetSize(Bundle(), listOf(SizeF(width.value, height.value)))
    } else {
        val w = width.value.roundToInt()
        val h = height.value.roundToInt()
        updateAppWidgetSize(Bundle(), w, h, w, h)
    }
}

@Composable
internal fun DraggedHomeWidget(arrangement: HomeArrangement) {
    val press = arrangement.draggedWidget ?: return
    val bounds = press.bounds
    val shape = RoundedCornerShape(Tokens.SmallRadius)
    val density = LocalDensity.current
    Box(
        Modifier.absoluteOffset {
            val topLeft = bounds.topLeft + arrangement.position - press.position
            IntOffset(topLeft.x.roundToInt(), topLeft.y.roundToInt())
        }.size(with(density) { bounds.width.toDp() }, with(density) { bounds.height.toDp() })
            .background(Tokens.Panel, shape).border(Dp.Hairline, Tokens.BrandBlue, shape),
    )
}
