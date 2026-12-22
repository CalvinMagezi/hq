package online.agenthq.home

import android.util.DisplayMetrics
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext

internal val LocalHomeIcons = compositionLocalOf<IconRenderer> { error("Home icons require a renderer") }

@Composable
internal fun HomeIcons(style: IconStyle, apps: List<LaunchableApp>?, content: @Composable () -> Unit) {
    val density = LocalDensity.current
    val pixels = with(density) { Tokens.AppIcon.roundToPx() }
    val dpi = (density.density * DisplayMetrics.DENSITY_DEFAULT).toInt()
    val manager = LocalContext.current.packageManager
    // App refreshes can replace icons even when their package names stay the same.
    val renderer = remember(style, apps, pixels, dpi, manager) {
        val glyphs = if (style == IconStyle.Hq && apps != null) resolveHqGlyphs(manager) else emptyMap()
        IconRenderer(style, pixels, dpi, glyphs)
    }
    // Draw the rest ahead of time, away from the main thread, so scrolling the app list stays smooth.
    LaunchedEffect(renderer) {
        withContext(Dispatchers.Default) {
            apps?.forEach {
                ensureActive()
                renderer.bitmapFor(it)
            }
        }
    }
    CompositionLocalProvider(LocalHomeIcons provides renderer, content = content)
}
