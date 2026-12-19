package online.agenthq.home

internal enum class WallpaperPreset(val label: Int) {
    Night(R.string.wallpaper_night),
    Grid(R.string.wallpaper_grid),
    Dusk(R.string.wallpaper_dusk);

    fun next(): WallpaperPreset = entries[(ordinal + 1) % entries.size]
}

private const val MAX_SCREEN_MULTIPLE = 2L

internal fun clampWallpaperDimension(requestedPx: Int, screenPx: Int): Int {
    require(screenPx > 0)
    val limit = (screenPx * MAX_SCREEN_MULTIPLE).coerceAtMost(Int.MAX_VALUE.toLong())
    return requestedPx.coerceIn(1, limit.toInt())
}
