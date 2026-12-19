package online.agenthq.home

import org.junit.Assert.assertEquals
import org.junit.Test

class WallpaperPresetTest {
    @Test fun cyclesNightGridDuskAndWraps() {
        assertEquals(WallpaperPreset.Grid, WallpaperPreset.Night.next())
        assertEquals(WallpaperPreset.Dusk, WallpaperPreset.Grid.next())
        assertEquals(WallpaperPreset.Night, WallpaperPreset.Dusk.next())
    }

    @Test fun keepsScreenSizeAndClampsOversizedAndNonPositiveDimensions() {
        val screenPx = 1080
        assertEquals(screenPx, clampWallpaperDimension(screenPx, screenPx))
        assertEquals(2160, clampWallpaperDimension(2160, screenPx))
        assertEquals(2160, clampWallpaperDimension(3000, screenPx))
        assertEquals(1, clampWallpaperDimension(0, screenPx))
        assertEquals(1, clampWallpaperDimension(-10, screenPx))
    }

    @Test fun doubledLimitDoesNotOverflow() {
        assertEquals(Int.MAX_VALUE, clampWallpaperDimension(Int.MAX_VALUE, Int.MAX_VALUE))
    }

    @Test(expected = IllegalArgumentException::class)
    fun rejectsMissingScreenSize() {
        clampWallpaperDimension(1080, 0)
    }
}
