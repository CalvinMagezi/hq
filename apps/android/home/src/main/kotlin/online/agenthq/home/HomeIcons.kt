package online.agenthq.home

import android.util.DisplayMetrics
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalDensity
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext

internal val LocalHomeIcons = compositionLocalOf<IconRenderer> { error("Home icons require a renderer") }

@Composable
internal fun HomeIcons(style: IconStyle, snapshot: LauncherSnapshot?, content: @Composable () -> Unit) {
    val density = LocalDensity.current
    val pixels = with(density) { Tokens.AppIcon.roundToPx() }
    val dpi = (density.density * DisplayMetrics.DENSITY_DEFAULT).toInt()
    val glyphs = snapshot?.glyphs?.takeIf { style == IconStyle.Hq }.orEmpty()
    // Kept when the app list changes: an updated app is a new entry in it, so only its icon is drawn again.
    val renderer = remember(style, glyphs, pixels, dpi) { IconRenderer(style, pixels, dpi, glyphs) }
    val apps = snapshot?.apps
    // Draw the rest ahead of time, away from the main thread, so scrolling the app list stays smooth.
    LaunchedEffect(renderer, apps) {
        withContext(Dispatchers.Default) {
            apps?.forEach {
                ensureActive()
                renderer.bitmapFor(it)
            }
        }
    }
    CompositionLocalProvider(LocalHomeIcons provides renderer, content = content)
}
