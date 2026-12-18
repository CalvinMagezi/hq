package online.agenthq.home

import android.util.DisplayMetrics
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalDensity

internal val LocalHomeIcons = compositionLocalOf<IconRenderer> { error("Home icons require a renderer") }

@Composable
internal fun HomeIcons(style: IconStyle, apps: List<LaunchableApp>?, content: @Composable () -> Unit) {
    val density = LocalDensity.current
    val pixels = with(density) { Tokens.AppIcon.roundToPx() }
    val dpi = (density.density * DisplayMetrics.DENSITY_DEFAULT).toInt()
    // App refreshes can replace icons even when their package names stay the same.
    val renderer = remember(style, apps, pixels, dpi) { IconRenderer(style, pixels, dpi) }
    CompositionLocalProvider(LocalHomeIcons provides renderer, content = content)
}
