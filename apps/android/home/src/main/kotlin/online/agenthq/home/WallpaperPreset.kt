package online.agenthq.home

import androidx.annotation.DrawableRes
import androidx.compose.ui.graphics.Color

/**
 * A website artwork scene: [cx], [cy] and [artW] name the area of interest in the 1600x995 image,
 * [glow] and [glowAlpha] tint the soft ellipse behind it.
 */
internal class WallpaperScene(
    @DrawableRes val art: Int,
    val cx: Float,
    val cy: Float,
    val artW: Float,
    val glow: Color,
    val glowAlpha: Float,
)

internal enum class WallpaperPreset(val label: Int, val scene: WallpaperScene? = null) {
    Night(R.string.wallpaper_night),
    Grid(R.string.wallpaper_grid),
    Dusk(R.string.wallpaper_dusk),
    Busy(R.string.wallpaper_busy, WallpaperScene(R.drawable.scene_busy, 1195f, 505f, 680f, Tokens.BrandBlue, 0.28f)),
    Calm(R.string.wallpaper_calm, WallpaperScene(R.drawable.scene_calm, 1200f, 620f, 670f, Tokens.Indigo, 0.55f)),
    Private(R.string.wallpaper_private, WallpaperScene(R.drawable.scene_private, 1178f, 505f, 715f, Tokens.Green, 0.18f)),
    Climbing(R.string.wallpaper_climbing, WallpaperScene(R.drawable.scene_climbing, 795f, 487f, 970f, Tokens.BrandBlue, 0.24f)),
    Syncing(R.string.wallpaper_syncing, WallpaperScene(R.drawable.scene_syncing, 1185f, 622f, 660f, Tokens.Green, 0.16f));

    fun next(): WallpaperPreset = entries[(ordinal + 1) % entries.size]
}

private const val MAX_SCREEN_MULTIPLE = 2L

internal fun clampWallpaperDimension(requestedPx: Int, screenPx: Int): Int {
    require(screenPx > 0)
    val limit = (screenPx * MAX_SCREEN_MULTIPLE).coerceAtMost(Int.MAX_VALUE.toLong())
    return requestedPx.coerceIn(1, limit.toInt())
}

internal const val ART_WIDTH_PX = 1600f
internal const val ART_HEIGHT_PX = 995f
private const val SIDE_MARGIN_DP = 18f
private const val CENTRE_Y_FRACTION = 0.44f
private const val FADE_FRACTION = 0.29f
private const val GLOW_WIDTH_FRACTION = 0.62f
private const val GLOW_FLATTEN = 0.72f

/** Where the art lands on the screen, and where the glow and bottom fade sit; all in pixels. */
internal data class SceneGeometry(
    val scale: Float,
    val left: Float,
    val top: Float,
    val centreX: Float,
    val centreY: Float,
    val glowRadiusX: Float,
    val glowRadiusY: Float,
    val fadeTop: Float,
)

/** Pure: the area of interest fits the width minus 18dp each side, centred, its centre at 44% of the height. */
internal fun sceneGeometry(
    scene: WallpaperScene,
    widthPx: Int,
    heightPx: Int,
    density: Float,
): SceneGeometry {
    val width = widthPx.toFloat()
    val height = heightPx.toFloat()
    val scale = (width - 2f * SIDE_MARGIN_DP * density).coerceAtLeast(1f) / scene.artW
    val centreX = width / 2f
    val centreY = height * CENTRE_Y_FRACTION
    val radiusX = width * GLOW_WIDTH_FRACTION
    return SceneGeometry(
        scale = scale,
        left = centreX - scene.cx * scale,
        top = centreY - scene.cy * scale,
        centreX = centreX,
        centreY = centreY,
        glowRadiusX = radiusX,
        glowRadiusY = radiusX * GLOW_FLATTEN,
        fadeTop = height * (1f - FADE_FRACTION),
    )
}
