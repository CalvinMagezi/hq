package online.agenthq.home

import org.junit.Assert.assertEquals
import org.junit.Test

class WallpaperPresetTest {
    @Test fun cyclesAllEightAndWraps() {
        val seen = mutableListOf<WallpaperPreset>()
        var preset = WallpaperPreset.Night
        repeat(8) { seen += preset; preset = preset.next() }
        assertEquals(WallpaperPreset.entries.toList(), seen)
        assertEquals(8, seen.toSet().size)
        assertEquals(WallpaperPreset.Night, preset)
    }

    @Test fun sceneFitsWidthMinusMarginsCentredAt44Percent() {
        val scene = WallpaperPreset.Busy.scene!!
        val g = sceneGeometry(scene, 1080, 2400, 3f)
        assertEquals((1080f - 108f) / 680f, g.scale, 1e-4f)
        // The area of interest centre lands at the horizontal middle and 44% of the height.
        assertEquals(540f, g.left + scene.cx * g.scale, 1e-2f)
        assertEquals(1056f, g.top + scene.cy * g.scale, 1e-2f)
        assertEquals(2400f * 0.71f, g.fadeTop, 1e-2f)
    }

    @Test fun onlyTheFiveScenesCarryArt() {
        assertEquals(5, WallpaperPreset.entries.count { it.scene != null })
        assertEquals(null, WallpaperPreset.Dusk.scene)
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
