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
internal fun HomeIcons(
    style: IconStyle,
    snapshot: LauncherSnapshot?,
    warm: List<LaunchableApp>,
    content: @Composable () -> Unit,
) {
    val density = LocalDensity.current
    val pixels = with(density) { Tokens.AppIcon.roundToPx() }
    val dpi = (density.density * DisplayMetrics.DENSITY_DEFAULT).toInt()
    val glyphs = snapshot?.glyphs?.takeIf { style == IconStyle.Hq }.orEmpty()
    // Kept when the app list changes: an updated app is a new entry in it, so only its icon is drawn again.
    val renderer = remember(style, glyphs, pixels, dpi) { IconRenderer(style, pixels, dpi, glyphs) }
    // Draw ahead of time, away from the main thread, what home is going to picture.
    LaunchedEffect(renderer, warm) {
        withContext(Dispatchers.Default) {
            for (app in warm) {
                ensureActive()
                if (!renderer.warm(app)) break
            }
        }
    }
    CompositionLocalProvider(LocalHomeIcons provides renderer, content = content)
}

/**
 * The icons home will picture, most certain first. The Minimal home lists apps by name, so only HQ, the
 * favourites and the suggestions are ever drawn, and the rest of the phone's apps cost nothing.
 */
internal fun iconsToWarm(
    snapshot: LauncherSnapshot?,
    style: HomeStyle,
    favourites: HomeFavourites,
    ranked: List<String>,
): List<LaunchableApp> {
    if (snapshot == null) return emptyList()
    val byId = snapshot.byId
    val hq = snapshot.apps.filter { it.packageName == HQ_PACKAGE }
    val wanted = if (style == HomeStyle.Minimal) {
        val docked = hq.map { it.id } + favourites.ids
        hq + favourites.resolve(byId) + suggestedApps(ranked, byId, docked.toHashSet())
    } else {
        (snapshot.layout.dock + snapshot.layout.grid).mapNotNull { id -> id?.let(byId::get) } + snapshot.apps
    }
    return wanted.distinctBy { it.id }
}
