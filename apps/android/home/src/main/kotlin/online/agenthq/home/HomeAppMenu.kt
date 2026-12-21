package online.agenthq.home

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import kotlin.math.roundToInt

@Composable
internal fun HomeAppMenu(
    press: HomePress,
    arrangement: HomeArrangement,
    actions: HomeActions,
    reduceMotion: Boolean,
) {
    val shortcuts = remember(press) {
        actions.shortcuts(press.app).mapNotNull { info ->
            (info.shortLabel ?: info.longLabel)?.toString()?.takeIf(String::isNotBlank)?.let { it to info }
        }
    }
    val close = { arrangement.menu = null }
    val shape = RoundedCornerShape(Tokens.SmallRadius)
    val position = remember(press) { HomeMenuPosition(press.position) }
    Popup(position, onDismissRequest = close, properties = PopupProperties(focusable = true)) {
        Column(
            Modifier.width(Tokens.MenuWidth).clip(shape).background(Tokens.Panel)
                .border(Dp.Hairline, Tokens.Hairline, shape).verticalScroll(rememberScrollState()),
        ) {
            shortcuts.forEach { (label, shortcut) ->
                MenuItem(label, close) { actions.launchShortcut(shortcut) }
            }
            if (shortcuts.isNotEmpty()) Box(Modifier.fillMaxWidth().height(Dp.Hairline).background(Tokens.Hairline))
            if (actions.homeStyle == HomeStyle.Minimal) {
                if (press.app.packageName != HQ_PACKAGE) {
                    val favourite = press.app.id in actions.favourites
                    val label = if (favourite) R.string.remove_favourite else R.string.add_favourite
                    MenuItem(stringResource(label), close) { actions.toggleFavourite(press.app) }
                }
                MenuItem(stringResource(R.string.app_info), close) { actions.appInfo(press.app) }
            } else {
                MenuItem(stringResource(R.string.app_info), close) { actions.appInfo(press.app) }
                MenuItem(stringResource(R.string.remove_from_home), close) { actions.remove(press) }
                MenuItem(stringResource(R.string.edit_home), close) { arrangement.editing = true }
                val motionLabel = if (reduceMotion) R.string.enable_motion else R.string.reduce_motion
                MenuItem(stringResource(motionLabel), close, actions::toggleMotion)
            }
        }
    }
}

@Composable
private fun MenuItem(label: String, close: () -> Unit, action: () -> Unit) {
    HomeButton(label, { close(); action() }, Modifier.fillMaxWidth())
}

private class HomeMenuPosition(private val point: Offset) : PopupPositionProvider {
    override fun calculatePosition(
        anchorBounds: IntRect,
        windowSize: IntSize,
        layoutDirection: LayoutDirection,
        popupContentSize: IntSize,
    ): IntOffset {
        val x = anchorBounds.left + point.x.roundToInt() - popupContentSize.width / 2
        val anchorY = anchorBounds.top + point.y.roundToInt()
        val maxX = (windowSize.width - popupContentSize.width).coerceAtLeast(0)
        val maxY = (windowSize.height - popupContentSize.height).coerceAtLeast(0)
        val y = if (anchorY <= maxY) anchorY else anchorY - popupContentSize.height
        return IntOffset(x.coerceIn(0, maxX), y.coerceIn(0, maxY))
    }
}
